// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';

const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
const endpoint = '/api/catalog/upload', toggle = '#catalog-upload-toggle';

async function open(t, width = 1280) {
  const home = mkdtempSync(path.join(tmpdir(), 'catalog-upload-'));
  let browser, host;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(binary, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await chromium.launch({executablePath: process.env.BILIKARA_BROWSER_EXECUTABLE});
  const phone = width <= 360;
  const context = await browser.newContext({viewport: {width, height: 800}, hasTouch: phone, reducedMotion: 'reduce'});
  if (phone) await context.addInitScript(() => {
    window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter', 'exit'].includes(raw)) return;
      const {id} = JSON.parse(raw);
      queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
    }};
  });
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage();
  page.on('pageerror', error => assert.fail(error.message));
  await page.goto(host.base);
  await page.waitForFunction(id => !document.querySelector(id).disabled, toggle);
  const show = async name => {
    if (!phone) return page.evaluate(name => activateHostWorkspace(name), name);
    await page.locator(`[data-android-page="${name === 'settings' ? 'my' : name}"]`).click();
    if (name === 'settings') await page.locator('#android-open-settings').click();
  };
  return {page, home, phone, show, saved: () => host.api(endpoint)};
}

test('a failed opt-out save still turns uploads off and warns about restart', async t => {
  const {page, home, show, saved} = await open(t);
  mkdirSync(path.join(home, 'catalog-upload.pending'));
  await page.evaluate(() => setLanguage('en'));
  await show('settings');
  await page.locator(toggle).focus();
  await page.keyboard.press('Space');
  const warning = /off.*could not be saved.*Restarting.*last saved setting/s;
  await page.locator('#app-toast').filter({hasText: warning}).waitFor();
  assert.deepEqual(await saved(), {enabled: false, temporary: true});
  await page.locator('#catalog-upload-message').filter({hasText: warning}).waitFor();
  assert.equal(await page.locator(toggle).isChecked(), false);
});

for (const width of [1280, 390, 360, 320]) {
  test(`uploads are on without a notice at ${width}px, and Settings turn them off`, {timeout: 60000}, async t => {
    const {page, phone, show, saved} = await open(t, width);
    const sent = [];
    page.on('request', request => { if (request.method() === 'POST' && new URL(request.url()).pathname === endpoint) sent.push(request.postDataJSON()); });
    if (phone) assert.equal(await page.evaluate(() => document.documentElement.dataset.hostLayout), 'portrait');
    await show('request');
    await page.locator('#url-input').waitFor();
    for (const lang of ['zh', 'en', 'ja']) {
      await page.evaluate(lang => setLanguage(lang), lang);
      assert.deepEqual(await page.evaluate(() => ({
        asked: [...document.querySelectorAll('[id^="catalog-upload"]')].filter(node => !node.closest('#catalog-upload-settings')).map(node => node.id),
        said: [...document.querySelectorAll('#catalog-upload-settings')].filter(node => node.getClientRects().length).length,
        toast: document.getElementById('app-toast').classList.contains('hidden'),
        below: [...document.querySelectorAll('#request-quick-panel > :not(#add-form, #request-session-user-notice)')].filter(node => node.getClientRects().length && node.textContent.trim()).length,
      })), {asked: [], said: 0, toast: true, below: 0}, `${lang} at ${width}px`);
    }
    assert.deepEqual(await saved(), {enabled: true});
    assert.deepEqual(sent, [], 'looking at the page saves nothing');
    await show('settings');
    const control = page.locator(toggle);
    await control.waitFor();
    assert.equal(await control.isChecked(), true);
    const alignment = await page.locator('#catalog-upload-label').evaluate(name => {
      const center = ({top, bottom}) => (top + bottom) / 2;
      const track = name.closest('.settings-switch-row').querySelector('.cache-preview-switch');
      return {
        height: name.parentElement.getBoundingClientRect().height,
        offset: center(name.getBoundingClientRect()) - center(track.getBoundingClientRect()),
      };
    });
    assert.ok(alignment.height >= 44 && Math.abs(alignment.offset) <= 1, `switch label at ${width}px: ${JSON.stringify(alignment)}`);
    assert.ok(await page.locator('#catalog-upload-description').evaluate(node =>
      node.scrollWidth <= node.clientWidth + 1 && /自動更新.*全曲.*再生回数、長さ/s.test(node.textContent)));
    await control.focus();
    for (const enabled of [false, true, false]) {
      await page.keyboard.press('Space');
      await page.waitForFunction(([id, checked]) => {
        const node = document.querySelector(id);
        return !node.disabled && node.checked === checked;
      }, [toggle, enabled]);
      assert.deepEqual(await saved(), {enabled});
      assert.equal(await control.evaluate(node => document.activeElement === node), true);
    }
    assert.deepEqual(sent, [{enabled: false}, {enabled: true}, {enabled: false}]);
    await page.reload();
    await page.waitForFunction(id => !document.querySelector(id).disabled, toggle);
    assert.equal(await control.isChecked(), false);
  });
}
