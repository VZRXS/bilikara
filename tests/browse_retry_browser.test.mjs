// A list that could not be read says so and offers to read it again, on both clients;
// a download that failed shows the same mark and reason on both.
import assert from 'node:assert/strict';
import {mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts} from './native_host_support.mjs';

const skip = process.platform !== 'linux';
let alpha;
before(async () => { if (!skip) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 300000});
const song = {bvid: 'BV1xx411c7mD', title: 'Song', url: 'https://www.bilibili.com/video/BV1xx411c7mD', duration: 60};
const page1 = {offset: 0, limit: 100, matched_count: 1, has_more: false, next_offset: 1};
const owner = {uid: '42', name: 'Uploader', count: 1}, folder = {id: '42:7', uid: '42', folder_id: '7', media_id: '7', title: 'Folder', count: 1};
const answers = {
  '/api/catalog/search': {...page1, items: [song], result_kind: 'songs'}, '/api/gatcha/search': {...page1, items: [song], result_kind: 'songs'},
  '/api/d1/category-browse': {...page1, items: [song], tags: []}, '/api/d1/browse': {kind: 'name', letter: 'A', tags: [{tag: 'Ado', letter: 'A', count: 3, locale: ''}], items: []},
  '/api/gatcha/browse': {owners: [owner], selected_uid: '', items: [], matched_count: 0, has_more: false},
  '/api/gatcha/favlist/browse': {folders: [folder], owners: [owner], selected_folder_id: '', items: [], matched_count: 0, has_more: false},
};

for (const client of ['desktop', 'phone', 'remote']) test(`${client}: every list that fails to load says so and loads on the second try`, {skip, timeout: 90000}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-retry-'));
  removeAfterHosts(t, home);
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  t.after(() => host.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const context = await browser.newContext({viewport: client === 'desktop' ? {width: 1440, height: 900} : {width: 390, height: 844}, hasTouch: client !== 'desktop', reducedMotion: 'reduce'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  let failing = true;
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    const data = answers[url.pathname];
    if (data) return failing ? route.fulfill({status: 502, json: {ok: false, error: '共享曲库暂时不可用'}}) : route.fulfill({json: {ok: true, data}});
    if (url.pathname !== '/' || client !== 'phone') return route.continue();
    const response = await route.fetch();
    return route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, 'data-host-platform="android"')});
  });
  const page = await context.newPage(), remote = client === 'remote';
  page.setDefaultTimeout(8000);
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  if (remote) {
    await page.locator('#remote-identity-input').fill('Phone'); await page.locator('#remote-identity-submit').click();
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  } else if (client === 'phone') await page.locator('[data-android-page="request"]').click();
  else await page.evaluate(() => activateHostWorkspace('request'));
  const p = remote ? 'remote-' : '', press = selector => page.evaluate(selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length).click(), selector);
  const first = async view => {
    const back = page.locator(remote ? '#remote-request-secondary-back' : '[data-request-back]').filter({visible: true});
    if (await back.count()) await back.first().click();
    await press(`[data-${p}request-view="${view}"]`);
  };
  const views = {
    shared: async () => { await first('search'); await press(`[data-${p}search-mode="shared"]`); await page.locator('#shared-search-query').fill('song'); await page.locator('#shared-search-button').click(); },
    local: async () => { await press(`[data-${p}search-mode="local"]`); await page.locator('#search-query').fill('song'); await page.locator('#search-button').click(); },
    category: async () => { await first('discover'); await press(`[data-${p}discover-mode="categories"]`); await press('[data-category-id]'); },
    names: async () => { await press(`[data-${p}discover-mode="name"]`); await press('[data-letter="A"]'); },
    uids: async () => { await first('sources'); await press(`[data-${p}sources-mode="uids"]`); },
    favorites: async () => { await press(`[data-${p}sources-mode="favorites"]`); },
  };
  const failed = () => page.evaluate(() => [...document.querySelectorAll('.search-empty.is-failed')].filter(node => node.getClientRects().length).map(node => node.textContent));
  // Search without a word is no failure of the catalog.
  for (const mode of ['shared', 'local']) {
    await first('search'); await press(`[data-${p}search-mode="${mode}"]`);
    await page.locator(mode === 'shared' ? '#shared-search-button' : '#search-button').click();
    assert.deepEqual(await failed(), [], `${mode}: no word`);
  }
  for (const [name, open] of Object.entries(views)) {
    failing = true;
    await open();
    await page.waitForFunction(() => [...document.querySelectorAll('.search-empty.is-failed')].some(node => node.getClientRects().length)).catch(() => assert.fail(`${name}: no line about the failure`));
    assert.deepEqual(await failed(), [await page.evaluate(() => t('search.loadFailed') + t('search.retry'))], name);
    failing = false;
    await press('[data-browse-retry]');
    await page.waitForFunction(() => [...document.querySelectorAll('.search-result-item, .tag-browser-tag, .follow-up-button')].some(node => node.getClientRects().length)).catch(() => assert.fail(`${name}: nothing after the second try`));
    assert.deepEqual(await failed(), [], name);
  }
  // News from the Host between press and release must not take the letter away.
  await first('discover'); await press(`[data-${p}discover-mode="artist"]`);
  const letter = page.locator('[data-letter="A"]').filter({visible: true}), box = await letter.boundingBox();
  await letter.focus();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  assert.ok(await letter.evaluate((node, remote) => { remote ? renderD1BrowseView("artist") : syncDiscoverModeSelection(); return node.isConnected && document.activeElement === node; }, remote), 'the same button, still focused');
  await page.mouse.up();
  await page.locator('.tag-browser-tag').filter({visible: true}).first().waitFor();
  if (!remote) return;
  // A reason the Host really gives, told in the words of the page.
  const reason = await page.evaluate(() => t('cache.reason.unavailable'));
  const row = await page.evaluate(() => {
    state.data = {...state.data, playlist: ['failed', 'pending'].map((status, index) => ({id: `song-${index}`, display_title: 'Song', requester_name: 'Phone', cache_status: status, cache_message: status === 'failed' ? '视频播放地址不可用: forbidden' : ''}))};
    renderQueue(state.data.playlist);
    return [...document.querySelectorAll('.queue-item')].map(node => { const shown = name => node.querySelector(name).getClientRects().length > 0;
      return {error: shown('.queue-badge-error'), number: shown('.queue-badge-label'), note: shown('.queue-note') && node.querySelector('.queue-note').textContent, red: getComputedStyle(node.querySelector('.queue-order')).borderColor}; });
  });
  assert.ok(row[0].error && !row[0].number && row[0].note === reason, JSON.stringify(row));
  assert.ok(!row[1].error && row[1].number && row[1].note === false && row[0].red !== row[1].red, JSON.stringify(row));
});
