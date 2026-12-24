// Text uses the sizes and line heights of one table (AGENTS.md §5.3). This
// reads every text of the Host, the Remote and the audience, hidden pages too
// and in the states that show more (hidden_states_support.mjs), so that a new
// size, weight or a fractional line height is named here.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {CLIENTS, readAudience, readEveryState} from './hidden_states_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const STYLES = ['12px/16px', '14px/20px', '14px/22px', '16px/24px', '18px/24px', '20px/28px', '22px/28px', '24px/32px', '28px/34px',
  // Song titles that may take two lines, on cards and in lists.
  '14px/16px', '16px/20px'];
// Glyphs and brand marks, posters with their own scale, and one-line text that
// a control or row of fixed height centers itself.
const OTHER = ['button', 'select', 'input', 'textarea', 'svg', 'template', '.contextual-info-glyph', 'h1', '.song-detail-cover-fallback', '.gatcha-dice-fallback',
  '#play-stats', '[class*="player-delay"]', '.project-link', '.cache-panel-version', '.primary-button', '.ghost-button', '.owner-badge',
  '.av-sync-input-wrap', '.remote-input-wrap', '.internet-remote-duration-control', '.native-alpha-notice', '#stage-invite-qr-placeholder', '.remote-head',
  // The audience's own scale; the cast renderer draws the last three too (fixtures/cast_stage.json).
  '.presentation-output-empty', '.presentation-output-error', '.presentation-feedback', '.fullscreen-request-toast'];
// Text in a button that is more than its label: several lines, or a row's title.
const IN_BUTTONS = ['#network-status-summary', '.remote-menu-section-title', '.playback-dock-title', '.presentation-display-name', '.presentation-display-detail', '.presentation-display-state'];

// Texts whose wrong style is another line of the table.
const EXACT = {'.announcement-markdown p': '14px/22px', '#user-sync-privacy': '14px/22px', '.is-management-layout #internet-remote-current-password': '14px/20px'};

const read = ([styles, other, inButtons, exact]) => {
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), odd = {};
  let count = 0;
  const weights = new Set();
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const text = node.textContent.trim(), parent = node.parentElement;
    if (text && !parent.closest('script, style, option, #play-stats')) weights.add(getComputedStyle(parent).fontWeight);
    if (!/\p{L}{2}/u.test(text) || parent.closest('script, style, option') || parent.closest(other.join()) && !parent.closest(inButtons.join())) continue;
    const style = getComputedStyle(parent), key = `${style.fontSize}/${style.lineHeight}`;
    count++;
    if (!styles.includes(key)) odd[`${parent.id ? '#' + parent.id : '.' + (parent.className || parent.parentElement.className || parent.parentElement.id)} ${text.slice(0, 16)}`] = key;
  }
  const wrong = {};
  for (const [selector, expected] of Object.entries(exact)) for (const node of document.querySelectorAll(selector)) {
    const style = getComputedStyle(node), key = `${style.fontSize}/${style.lineHeight}`;
    if (key !== expected) wrong[selector] = key;
  }
  return {count, odd, exact: wrong, weights: [...weights], found: [...inButtons, ...Object.keys(exact)].filter(selector => document.querySelector(selector)?.textContent.trim())};
};

test('text keeps to one table of sizes and line heights', {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 240000}, async t => {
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
  const input = [STYLES, OTHER, IN_BUTTONS, EXACT], found = new Set();
  const check = (place, {odd, exact, weights}) => {
    assert.deepEqual(odd, {}, `${place}: use a style of the table, or name the exception in this test`);
    assert.deepEqual(exact, {}, `${place}: use the style of this role`);
    assert.deepEqual(weights.filter(weight => !['400', '700'].includes(weight)), [], place);
  };
  await Promise.all(CLIENTS.map(async client => {
    for (const [state, page] of await readEveryState(browser, host, client, read, input)) {
      check(`${client[1]}, ${state}`, page);
      assert.ok(page.count > 80, `${client[1]}, ${state}: ${page.count}`);
      page.found.forEach(selector => found.add(selector));
    }
  }));
  for (const [state, page] of await readAudience(browser, host, read, input)) check(`audience, ${state}`, page);
  assert.deepEqual([...IN_BUTTONS, ...Object.keys(EXACT)].filter(selector => !found.has(selector)), [], 'every named text was there in some state');
});
