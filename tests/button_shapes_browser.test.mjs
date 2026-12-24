// Text buttons have two shapes, by where they stand (AGENTS.md §5.3): a square
// for an action of its own, a pill for a small action beside a row's content.
// This reads every text button of the Host and the Remote, hidden ones too, so a
// new one in some third style fails here instead of being noticed later.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
// Not text buttons in this sense, each with a role of its own.
const OTHER_ROLES = [
  // Parts of a segmented control, of the rail or of the dock.
  '[role="tab"]', '.mode-button', '.work-rail-button', '#android-host-dock button', '.android-page-tabs button', '.request-mode-back', '.remote-request-secondary-back',
  // Number steps with the reset beside them, and values that open an editor.
  '[class*="-step-button"]', '[class*="-reset-button"]:not(.cache-data-reset-button)', '[data-volume-step]', '[data-volume-reset]', '[class*="volume-value"]',
  // Round transport controls and icons that carry a countdown or a sign.
  '.player-transport-button', '#presentation-host-controls button', '.banner-close', '.icon-close', '#native-session-dismiss', '#dismiss-backup-button', '.critical-banner-region button',
  // Rows that open a page or a section, names that open details, choices in lists.
  '.android-menu-row', '.remote-menu-section-toggle', '.cast-device-toggle', '#binding-video-toggle', '#binding-audio-toggle', '.internet-remote-disclosure', '[data-catalog-tool]',
  '.playback-dock *', '#playback-dock', '.playback-dock-summary', '[class*="category"] button', '[class*="cover"]', '[data-catalog-category]', '.song-detail-bilibili-link', '[class*="letter"]',
  // Glyphs of the window frame.
  '.window-control-button',
  // Menu triggers of the top bar: squares with bold text.
  '#remote-mini-trigger', '#presentation-settings-toggle', '#cache-settings-toggle', '#stage-controls-toggle', '#presentation-output-button',
];

test('every text button is a square or a pill', {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 120000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Button shapes '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  for (const [client, platform, viewport] of [['/', 'desktop', {width: 1280, height: 800}], ['/', 'android', {width: 390, height: 844}], ['/remote', 'remote', {width: 390, height: 844}]]) {
    const context = await browser.newContext({viewport, hasTouch: platform !== 'desktop', isMobile: platform !== 'desktop', reducedMotion: 'reduce'});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    if (platform !== 'remote') await context.route(url => url.pathname === '/', async route => {
      const response = await route.fetch();
      await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
    });
    const page = await context.newPage();
    await page.goto(host.base + client);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const buttons = await page.evaluate(others => {
      setLanguage('zh');
      const result = [];
      for (const node of document.querySelectorAll('button')) {
        const text = node.textContent.replace(/\s+/g, '');
        if (!/[\p{L}\p{N}]/u.test(text) || text === 'i' || others.some(selector => node.matches(selector))) continue;
        const hidden = node.hidden; node.hidden = false;
        const style = getComputedStyle(node), label = [...node.querySelectorAll('span')].find(span => span.textContent.trim() && !span.closest('svg')) || node, type = getComputedStyle(label);
        // Some keep a large transparent target around the visible pill.
        const shape = style.backgroundColor === 'rgba(0, 0, 0, 0)' && label !== node && type.borderTopLeftRadius === '999px' ? type : style;
        result.push({name: node.id || node.className || text, text: text.slice(0, 16), height: shape.height === 'auto' ? shape.minHeight : shape.height, minHeight: shape.minHeight,
          radius: shape.borderTopLeftRadius, size: type.fontSize, weight: type.fontWeight});
        node.hidden = hidden;
      }
      return result;
    }, OTHER_ROLES);
    assert.ok(buttons.length > 25, `${platform}: ${buttons.length}`);
    const pill = button => button.radius === '999px';
    const odd = buttons.filter(button => pill(button)
      ? !(button.height === '32px' && button.size === '12px' && button.weight === '700')
      : !(button.radius === '14px' && button.size === '16px' && button.weight === '400' && [button.height, button.minHeight].includes('44px')));
    assert.deepEqual(odd, [], `${platform}: use the pill or the square of ui-surfaces.css, or name the role in this test`);
    assert.ok(buttons.some(pill) && buttons.some(button => !pill(button)));
    await context.close();
  }
});
