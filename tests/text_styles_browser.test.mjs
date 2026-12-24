// Text uses the sizes and line heights of one table (AGENTS.md §5.3). This
// reads every text of the Host and the Remote, hidden pages too, so that a new
// size, weight or a fractional line height is named here.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const STYLES = ['12px/16px', '14px/20px', '14px/22px', '16px/24px', '18px/24px', '20px/28px', '22px/28px', '24px/32px', '28px/34px',
  // Song titles that may take two lines, on cards and in lists.
  '14px/16px', '16px/20px'];
// Glyphs and brand marks, posters with their own scale, and one-line text that
// a control or row of fixed height centers itself.
const OTHER = ['button', 'select', 'input', 'textarea', 'svg', 'template', '.contextual-info-glyph', 'h1', '.song-detail-cover-fallback', '.gatcha-dice-fallback',
  '#play-stats', '[class*="player-delay"]', '.project-link', '.cache-panel-version', '.primary-button', '.ghost-button', '#ktv-open-wechat',
  '.av-sync-input-wrap', '.remote-input-wrap', '.internet-remote-duration-control', '.native-alpha-notice', '#stage-invite-qr-placeholder', '.remote-head'];

test('text keeps to one table of sizes and line heights', {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 120000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Text styles '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  await Promise.all([['/', 'desktop', 1280], ['/', 'android', 390], ['/remote', 'remote', 390]].map(async ([url, platform, width]) => {
    const context = await browser.newContext({viewport: {width, height: 844}, hasTouch: platform !== 'desktop', isMobile: platform !== 'desktop'});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    if (platform !== 'remote') await context.route(target => target.pathname === '/', async route => {
      const response = await route.fetch();
      await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
    });
    const page = await context.newPage();
    await page.goto(host.base + url);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const {count, odd, weights} = await page.evaluate(([styles, other]) => {
      setLanguage('zh');
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), odd = {};
      let count = 0;
      const weights = new Set();
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const text = node.textContent.trim(), parent = node.parentElement;
        if (text && !parent.closest('script, style, option, #play-stats')) weights.add(getComputedStyle(parent).fontWeight);
        if (!/\p{L}{2}/u.test(text) || parent.closest('script, style, option') || parent.closest(other.join())) continue;
        const style = getComputedStyle(parent), key = `${style.fontSize}/${style.lineHeight}`;
        count++;
        if (!styles.includes(key)) odd[`${parent.id ? '#' + parent.id : '.' + (parent.className || parent.parentElement.className || parent.parentElement.id)} ${text.slice(0, 16)}`] = key;
      }
      return {count, odd, weights: [...weights].sort()};
    }, [STYLES, OTHER]);
    assert.ok(count > 80, `${platform}: ${count}`);
    assert.deepEqual(odd, {}, `${platform}: use a style of the table, or name the exception in this test`);
    assert.deepEqual(weights, ['400', '700'], platform);
    await context.close();
  }));
});
