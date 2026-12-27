// Help buttons stand in one place and answer in one area on every client
// (AGENTS.md §5.3): 13px behind the text they explain, level with its first
// line, 32px targets for a mouse and 44px for touch, free of other controls.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
const parts = '{preferred_page: 1, pages: [{page: 1, part: "A", duration: 30}, {page: 2, part: "B", duration: 40}]}';
const press = selector => `document.querySelector('${selector}').click()`;
const casting = `(() => {
  fetchState = async () => {}; state.eventSource?.close();
  state.data = {...state.data, cast: {...state.data.cast, phase: 'active', connected: true, busy: false}, cast_connection: {...state.data.cast_connection, connected: true, room_name: 'TV', connection_type: 'dlna', busy: false},
    media_output: {...state.data.media_output, available: true, can_manage: true, authorized: true, busy: false, target: 'cast', requested_target: 'cast', status: 'streaming'}};
  BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
  document.querySelector('#presentation-settings-toggle').click();
})()`;
const HOST = {playback: '0', cast: casting, access: 'setRemoteQrPinned(true)', parts: `openBindingModal({}, ${parts})`, devices: `BilikaraCast.show('devices')`,
  settings: `document.querySelector('#work-rail-settings')?.getClientRects().length ? document.querySelector('#work-rail-settings').click() : (document.querySelector('[data-android-page="my"]').click(), document.querySelector('#android-open-settings').click())`};
const REMOTE = {sheet: press('#playback-dock'), parts: `openBindingSheet({}, ${parts})`, export: `document.getElementById('history-export-dialog').showModal()`,
  menu: `document.querySelector('#remote-menu-toggle').click(); document.querySelector('#ktv-menu-toggle').click()`, cast: `document.getElementById('ktv-remote-modal').showModal()`};

// Every help button that is on screen and not covered, against the text before it.
const measure = () => [...document.querySelectorAll('.cache-advanced-info-button, .remote-info-button')].flatMap(button => {
  const glyph = button.querySelector('.contextual-info-glyph');
  if (!glyph?.getClientRects().length || getComputedStyle(button).visibility === 'hidden') return [];
  button.scrollIntoView({block: 'center'});
  const box = button.getBoundingClientRect(), icon = glyph.getBoundingClientRect(), y = box.top + box.height / 2;
  const own = (x, y) => button.contains(document.elementFromPoint(x, y));
  if (!own(icon.left + 9, icon.top + 9)) return [];
  const corners = [[box.left + 4, y], [box.right - 4, y], [box.left + box.width / 2, box.top + 4], [box.left + box.width / 2, box.bottom - 4]];
  // Half behind an open menu or dialog is not on screen either.
  const panel = node => node?.closest('dialog, [role="dialog"], .selection-modal, #remote-mini-popover');
  if (corners.some(([x, y]) => panel(document.elementFromPoint(x, y)) !== panel(button))) return [];
  let text = null;
  for (let row = button.parentElement; row && !text; row = row.parentElement) {
    const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (!node.textContent.trim() || button.contains(node) || node.parentElement.closest('[role="tooltip"], .sr-only')) continue;
      const range = document.createRange(); range.selectNodeContents(node);
      for (const line of range.getClientRects()) if (line.width && line.right <= icon.left + 1 && line.top < icon.bottom && line.bottom > icon.top && (!text || line.right > text.right))
        text = {right: line.right, middle: line.top + line.height / 2, words: node.textContent.trim().slice(0, 14)};
    }
  }
  return [{help: button.getAttribute('aria-describedby') || button.id, text: text?.words, gap: text && Math.round((icon.left - text.right) * 10) / 10,
    level: text && Math.round((icon.top + icon.height / 2 - text.middle) * 10) / 10, size: [box.width, box.height],
    free: corners.every(([x, y]) => own(x, y))}];
});

test('help buttons keep one distance, level and target on every client', {skip, timeout: 120000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Help '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  const seen = {desktop: 0, android: 0, remote: 0}, odd = [];
  await Promise.all([['/', 'desktop', HOST, {width: 1280, height: 800}], ['/', 'android', HOST, {width: 390, height: 844}], ['/remote', 'remote', REMOTE, {width: 390, height: 844}]]
    .flatMap(([url, platform, places, viewport]) => Object.entries(places).map(async ([place, code]) => {
      const touch = platform !== 'desktop', context = await browser.newContext({viewport, hasTouch: touch, isMobile: touch, reducedMotion: 'reduce'});
      await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
      if (platform !== 'remote') await context.route(target => target.pathname === '/', async route => {
        const response = await route.fetch();
        await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
      });
      const page = await context.newPage();
      await page.goto(host.base + url);
      await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
      const name = page.locator('#remote-identity-input');
      if (platform === 'remote' && await name.isVisible()) {
        await name.fill('Phone ' + place); await page.keyboard.press('Enter');
        await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
      }
      await page.evaluate(code => { setLanguage('zh'); (0, eval)(code); document.activeElement?.blur(); }, code);
      await page.waitForFunction(() => document.getAnimations().every(animation => animation.playState !== 'running' || animation.effect.getTiming().iterations === Infinity));
      const buttons = await page.evaluate(measure), target = touch ? 44 : 32;
      seen[platform] += buttons.length;
      odd.push(...buttons.filter(button => !(button.free && button.size.every(side => Math.abs(side - target) < .1) && button.gap >= 12 && button.gap <= 14 && Math.abs(button.level) <= 1.5)).map(button => ({where: `${platform} ${place}`, ...button})));
      await context.close();
    })));
  assert.deepEqual(odd, []);
  assert.ok(Object.values(seen).every(count => count >= 7), JSON.stringify(seen));
});
