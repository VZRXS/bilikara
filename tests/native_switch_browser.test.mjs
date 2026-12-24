// iOS 17.4 and later replace the drawn switches by the system one; every other
// browser keeps them. The system control itself needs a device: here a browser
// only reports the property, so the test covers who gets it and what is shown.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const IPHONE = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1';
const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15';

test('only iOS with the system switch shows it; the drawn one stays everywhere else',
  {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 120000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Native switch '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await webkit.launch({headless: true});
  const open = async ({client, supported, userAgent, touchPoints = 0}) => {
    const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, ...(userAgent && {userAgent})});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.addInitScript(({supported, touchPoints}) => {
      if (supported) Object.defineProperty(HTMLInputElement.prototype, 'switch', {configurable: true, get() { return this.hasAttribute('switch'); }});
      Object.defineProperty(navigator, 'platform', {get: () => 'MacIntel'});
      Object.defineProperty(navigator, 'maxTouchPoints', {get: () => touchPoints});
    }, {supported, touchPoints});
    if (client === 'ios') await context.route(url => url.pathname === '/', async route => {
      const response = await route.fetch();
      await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, 'data-host-platform="ios"')});
    });
    const page = await context.newPage(), errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(host.base + (client === 'remote' ? '/remote' : '/'));
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const seen = await page.evaluate(() => ({
      native: document.documentElement.dataset.nativeSwitch === 'true',
      switches: [...document.querySelectorAll('input[type="checkbox"]')].filter(input => input.nextElementSibling?.matches('.cache-preview-switch, .cache-hires-switch') && !input.closest('label[hidden]')).map(input => {
        const own = getComputedStyle(input), drawn = getComputedStyle(input.nextElementSibling);
        return {id: input.id || input.className, attribute: input.hasAttribute('switch'), shown: own.position === 'static' && own.opacity === '1' && own.pointerEvents === 'auto',
          drawn: drawn.display !== 'none', color: own.accentColor};
      }),
      accents: ['light', 'dark', 'blue'].map(theme => {
        applyTheme(theme);
        const probe = document.createElement('i');probe.style.color = 'var(--accent)';document.body.append(probe);
        const input = document.querySelector('.cache-preview-field input[switch]'), result = [getComputedStyle(input).accentColor, getComputedStyle(probe).color];
        probe.remove();
        return result;
      }),
    }));
    assert.ok(seen.switches.length >= 2, JSON.stringify(seen));
    assert.ok(seen.switches.every(item => item.attribute), 'every drawn switch offers the system one: ' + JSON.stringify(seen.switches));
    assert.deepEqual(errors, []);
    return {page, seen, context};
  };
  for (const setup of [
    {client: 'ios', supported: true},
    {client: 'remote', supported: true, userAgent: IPHONE},
    {client: 'remote', supported: true, userAgent: MAC, touchPoints: 5},
  ]) {
    const {page, seen, context} = await open(setup);
    assert.equal(seen.native, true, JSON.stringify(setup));
    assert.ok(seen.switches.every(item => item.shown && !item.drawn), JSON.stringify(seen.switches));
    for (const [own, accent] of seen.accents) assert.equal(own, accent, 'the "on" color follows the theme');
    if (setup.client === 'ios') {
      await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); });
      await page.locator('[data-android-page="my"]').click();
      await page.locator('#android-open-settings').click();
      const input = page.locator('#requester-multicolor'), before = await input.isChecked();
      const row = await input.evaluate(node => node.closest('label').getBoundingClientRect().height);
      assert.ok(row >= 44, `the row keeps its touch target: ${row}`);
      await input.click();
      assert.equal(await input.isChecked(), !before, 'the control toggles once by itself');
      await page.locator('label[for="requester-multicolor"] .cache-panel-label').click();
      assert.equal(await input.isChecked(), before, 'and once by its label');
    }
    await context.close();
  }
  for (const setup of [
    {client: 'ios', supported: false},
    {client: 'android', supported: true},
    {client: 'remote', supported: false, userAgent: IPHONE},
    {client: 'remote', supported: true, userAgent: MAC},
  ]) {
    const {seen, context} = await open(setup);
    assert.equal(seen.native, false, JSON.stringify(setup));
    assert.ok(seen.switches.every(item => !item.shown && item.drawn), JSON.stringify(seen.switches));
    await context.close();
  }
});
