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
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';

const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
const endpoint = '/api/catalog/upload', notice = '#catalog-upload-notice', toggle = '#catalog-upload-toggle';

async function open(t, width = 1280, requester = '') {
  const home = mkdtempSync(path.join(tmpdir(), 'catalog-upload-'));
  let browser, host;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(binary, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  if (requester) await host.api('/api/session-users/add', {name: requester});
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
  // It stands with the quick request; a page that nobody opened has not shown it.
  if (phone) {
    assert.equal((await host.api(endpoint)).informed, false);
    await page.locator('[data-android-page="request"]').click();
  } else await page.evaluate(() => activateHostWorkspace('request'));
  await page.locator('#catalog-upload-notice-title').waitFor();
  return {page, home, saved: () => host.api(endpoint)};
}

test('the one-time notice leaves quick requests usable without answering', async t => {
  const {page, saved} = await open(t, 1280, 'Singer');
  const requests = [];
  await page.route('**/api/playlist/add', async route => {
    requests.push(route.request().postDataJSON());
    await route.fulfill({json: {ok: true, data: await page.evaluate(() => state.data)}});
  });
  await page.locator('[data-request-view="quick"]:visible').first().click();
  await page.locator('#url-input').fill('BV1xx411c7mD');
  assert.equal(await page.locator('#url-input').inputValue(), 'BV1xx411c7mD');
  await page.locator('#add-form button[type="submit"]').click();
  await waitFor(() => requests.length === 1, 'one quick request without answering the notice');
  assert.match(requests[0].url, /BV1xx411c7mD/);
  assert.equal(requests[0].requester_name, 'Singer');
  assert.ok(await page.locator('#catalog-upload-notice-title').isVisible());
  await waitFor(async () => (await saved()).informed, 'first visible notice');
  await page.reload();
  await page.waitForFunction(id => !document.querySelector(id).disabled, toggle);
  assert.equal(await page.locator(notice).isVisible(), false);
  assert.deepEqual(await saved(), {enabled: true, informed: true});
});

test('a failed opt-out save still turns uploads off and warns about restart', async t => {
  const {page, home, saved} = await open(t);
  await waitFor(async () => (await saved()).informed, 'first visible notice');
  mkdirSync(path.join(home, 'catalog-upload.pending'));
  await page.evaluate(() => setLanguage('en'));
  await page.locator('[data-catalog-upload-choice="off"]').click();
  await page.locator(notice).waitFor({state: 'hidden'});
  const warning = /off.*could not be saved.*Restarting.*last saved setting/s;
  await page.locator('#app-toast').filter({hasText: warning}).waitFor();
  assert.deepEqual(await saved(), {enabled: false, informed: true, temporary: true});
  await page.evaluate(() => activateHostWorkspace('settings'));
  await page.locator('#catalog-upload-message').filter({hasText: warning}).waitFor();
  assert.equal(await page.locator(toggle).isChecked(), false);
});

for (const [width, choice] of [[1280, 'off'], [390, 'keep'], [320, 'off'], [360, 'keep']]) {
  test(`upload notice at ${width}px: ${choice}, then change the setting`, {timeout: 60000}, async t => {
    const {page, saved} = await open(t, width);
    const text = page.locator('#catalog-upload-notice-text');
    await text.waitFor();
    for (const lang of ['zh', 'en', 'ja']) {
      await page.evaluate(lang => setLanguage(lang), lang);
      assert.match(await text.innerText(), {
        zh: /点过的歌和来源.*资料.*上传.*设置/s,
        en: /requested songs.*sources are uploaded.*Settings/is,
        ja: /リクエストした曲とソース.*送信.*設定/s,
      }[lang]);
      assert.equal(await text.evaluate(node => getComputedStyle(node).textWrapStyle), 'pretty');
      const place = await page.locator(notice).evaluate(node => {
        const box = node.getBoundingClientRect(), form = document.querySelector('#add-form').getBoundingClientRect();
        const under = [...document.querySelectorAll('button, a[href], select, input')].filter(other => {
          if (node.contains(other) || !other.checkVisibility({opacityProperty: true, visibilityProperty: true}) || other.closest('[inert]')) return false;
          const {left, right, top, bottom} = other.getBoundingClientRect();
          return Math.min(right, box.right) - Math.max(left, box.left) > 1 && Math.min(bottom, box.bottom) - Math.max(top, box.top) > 1;
        });
        return {inside: box.left >= 0 && box.right <= innerWidth && node.scrollWidth <= node.clientWidth + 1, below: box.top >= form.bottom,
          bar: Boolean(document.querySelector('.topbar').querySelector('[id^="catalog-upload"]')), under: under.map(other => other.id || other.className)};
      });
      assert.deepEqual(place, {inside: true, below: true, bar: false, under: []}, `${lang} at ${width}px`);
      assert.deepEqual(await page.locator('[data-catalog-upload-choice="off"] > span').evaluateAll(nodes => nodes.map(node => getComputedStyle(node).visibility)),
        ['visible', 'hidden'], 'Saving is hidden while idle');
    }
    assert.equal(await text.evaluate(node => getComputedStyle(node).wordBreak), 'auto-phrase');
    await page.locator(`[data-catalog-upload-choice="${choice}"]`).click();
    await page.locator(notice).waitFor({state: 'hidden'});
    assert.deepEqual(await saved(), {enabled: choice === 'keep', informed: true});
    if (width <= 360) {
      assert.equal(await page.evaluate(() => document.documentElement.dataset.hostLayout), 'portrait');
      await page.locator('[data-android-page="my"]').click();
      await page.locator('#android-open-settings').click();
    } else {
      await page.evaluate(() => activateHostWorkspace('settings'));
    }
    const control = page.locator(toggle);
    await control.waitFor();
    assert.equal(await control.isChecked(), choice === 'keep');
    const alignment = await page.locator('#catalog-upload-label').evaluate(name => {
      const center = ({top, bottom}) => (top + bottom) / 2;
      const track = name.closest('.settings-switch-row').querySelector('.cache-preview-switch');
      return {
        height: name.parentElement.getBoundingClientRect().height,
        offset: center(name.getBoundingClientRect()) - center(track.getBoundingClientRect()),
      };
    });
    assert.ok(alignment.height >= 44 && Math.abs(alignment.offset) <= 1, `switch label at ${width}px: ${JSON.stringify(alignment)}`);
    await control.focus();
    assert.ok(await page.locator('#catalog-upload-description').evaluate(node =>
      node.scrollWidth <= node.clientWidth + 1 && /自動更新.*全曲.*再生回数、長さ/s.test(node.textContent)));
    await page.keyboard.press('Space');
    await page.waitForFunction(([id, checked]) => {
      const node = document.querySelector(id);
      return !node.disabled && node.checked === checked;
    }, [toggle, choice === 'off']);
    assert.deepEqual(await saved(), {enabled: choice === 'off', informed: true});
    assert.equal(await page.locator(notice).isVisible(), false);
  });
}
