// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// The pages repaint while a button is held. A press whose button was rebuilt
// meanwhile is lost in every engine, and WebKit (macOS, Safari) loses it already
// when the label got a new text node with the same words. So an ordinary refresh
// leaves the inside of every control alone (writeLabel in static/export-guard.js).
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';
import {openCastMenu} from './browser/host_tool_navigation.mjs';
import {open, prepareHost, skip} from './browser/native_page.mjs';
import {root} from './desktop_construction_support.mjs';
import {CLIENTS, readEveryState} from './hidden_states_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

test.before(prepareHost, {timeout: 300000});

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;

// What a refresh without news for the reader replaces inside controls, and which controls it replaces whole.
const readReplaced = async () => {
  const CONTROL = 'button, a[href], summary, label, select, option, [role="button"], [role="tab"], [role="switch"], [role="option"]';
  const settle = async () => { for (let n = 0; n < 4; n += 1) await new Promise(requestAnimationFrame); await new Promise(done => setTimeout(done, 40)); };
  const name = node => node.id ? `#${node.id}` : node.dataset?.action ? `[data-action=${node.dataset.action}]` : `${node.tagName}.${String(node.className?.baseVal ?? node.className)}`;
  const song = id => ({id, item_incarnation_id: id, display_title: `Song ${id}`, requester_name: 'Singer', owner_name: 'Uploader', cache_status: 'ready', cache_message: '', duration: 90,
    audio_variants: ['a', 'b'].map(track => ({id: track, label: track, page: 1, audio_url: `/${track}`})), selected_audio_variant_id: 'a'});
  Object.assign(state.data, {current_item: song('now'), playlist: ['1', '2', '3'].map(song), history: ['4', '5'].map(song)});
  const refresh = async (seconds, progress) => {
    const [next, ...rest] = state.data.playlist;
    state.data = {...state.data, state_revision: (state.data.state_revision || 0) + 1, player_status: {...state.data.player_status, current_time: seconds},
      // A source that is fetched in the background says something new each time; more can be added meanwhile.
      gatcha: {...state.data.gatcha, background_busy: true, message: `Fetching ${progress}`, last_updated_at: seconds},
      playlist: [{...next, cache_status: 'downloading', cache_progress: progress, cache_activity_at: seconds}, ...rest]};
    render(); await settle();
  };
  await refresh(10, 20); await refresh(11, 21);
  const found = new Set();
  const watch = new MutationObserver(records => { for (const {target, removedNodes} of records) {
    const control = removedNodes.length && (target.closest ? target : target.parentElement)?.closest(CONTROL);
    if (control) found.add(`inside ${name(control)}`);
    for (const node of removedNodes) for (const part of node.querySelectorAll ? [node, ...node.querySelectorAll('*')] : []) if (part.matches(CONTROL)) found.add(`whole ${name(part)}`);
  } });
  watch.observe(document.documentElement, {childList: true, subtree: true});
  await refresh(12, 22); await refresh(13, 23);
  watch.disconnect();
  return {rows: document.querySelectorAll('[data-action="remove"], .queue-menu-button, .queue-item').length, controls: document.querySelectorAll(CONTROL).length, found: [...found]};
};

test('an ordinary refresh replaces nothing inside a button, in any state of the pages', {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 240000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Held buttons '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  for (const client of CLIENTS) for (const [state, {rows, controls, found}] of await readEveryState(browser, host, client, readReplaced)) {
    assert.deepEqual(found, [], `${client[1]}, ${state}: write a label with writeLabel, and keep the nodes of a list that has not changed`);
    assert.ok(rows > 0 && controls > 60, `${client[1]}, ${state}: ${rows} rows, ${controls} controls`);
  }
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: a press counts although the page repaints before the release`, {skip, timeout: 90000}, async t => {
  const {page} = await open(t, engine, 'desktop');
  await openCastMenu(page);
  const button = page.locator('#cast-open');
  await page.evaluate(() => { window.presses = 0; document.addEventListener('click', event => { if (event.target.closest('#cast-open')) { event.stopImmediatePropagation(); window.presses += 1; } }, true); });
  const press = async change => {
    await page.evaluate(() => { window.presses = 0; });
    const box = await button.boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2); await page.mouse.down();
    await page.evaluate(change); await page.mouse.up();
    return page.evaluate(() => window.presses);
  };
  assert.equal(await press(() => { render(); render(); }), 1, 'the same words again');
  assert.equal(await press(() => { BilikaraExportGuard.writeLabel(document.getElementById('cast-open'), t('cast.menuManage')); }), 1, 'other words');
  assert.equal(await button.textContent(), await page.evaluate(() => t('cast.menuManage')));
});
