// Real Host, Remote in a browser: Back closes what is open, goes up one level, then leaves the page.
import assert from 'node:assert/strict';
import {mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts} from './native_host_support.mjs';

const skip = process.platform !== 'linux';
let alpha;
before(async () => { if (!skip) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 300000});

for (const engine of [chromium, webkit]) test(`${engine.name()} Back on the Remote closes the top layer, then goes up, then leaves`, {skip, timeout: 90000}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-remote-back-'));
  removeAfterHosts(t, home);
  const media = ['video-reordered-start.mp4', 'audio.m4a'].map(name => path.join(root, 'tests/fixtures/bbdown', name));
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), ...media, '3'], isolatedEnvironment(home), true);
  t.after(() => host.close());
  const browser = await engine.launch();
  t.after(() => browser.close());
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, reducedMotion: 'reduce'});
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  await context.route(/\/api\/d1\/category-browse/, route => route.fulfill({json: {ok: true, data: {items: [{bvid: 'BV1xx411c7mD', title: 'Song', url: 'https://www.bilibili.com/video/BV1xx411c7mD', duration: 60}], matched_count: 1, has_more: false, offset: 0, limit: 100, next_offset: 1}}}));
  const page = await context.newPage(), errors = [];
  page.setDefaultTimeout(8000);
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + '/pic/icon.png');
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  // Registration cannot be dismissed, so it makes no entry.
  assert.equal(await page.evaluate(() => history.state?.remoteDepth || 0), 0);
  await page.locator('#remote-identity-input').fill('Phone'); await page.locator('#remote-identity-submit').click();
  await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  // A layer that is leaving absorbs a second press, as it does with Escape.
  const depth = count => page.waitForFunction(count => (history.state?.remoteDepth || 0) === count && openRemoteLevels() === count
    && !openRemoteModalLayers().some(layer => layer.closing?.()), count).catch(async () => {
    assert.fail(`${count} levels: ` + JSON.stringify(await page.evaluate(() => [history.state, openRemoteLevels(), openRemoteModalLayers().map(layer => layer.id), remoteLevelsUp().map(button => button.id || button.className), state.categoryBrowseSelectedId])));
  });
  const back = () => page.evaluate(() => { history.back(); });
  const media0 = await page.evaluate(() => { window.__same = true; return document.querySelectorAll('.queue-item').length; });
  assert.ok(media0 >= 1);

  // A drawer over the page, and a dialog over the drawer.
  await page.locator('#playback-dock').click(); await depth(1);
  await page.locator('#open-rating-button').click(); await depth(2);
  await back(); await depth(1);
  assert.equal(await page.evaluate(() => [Boolean(state.ratingPromptElement), playbackSheetIsOpen()].join()), 'false,true');
  await back(); await depth(0);
  assert.equal(await page.evaluate(() => playbackSheetIsOpen()), false);

  // Closed on the page: its entry goes too, and the next Back is not wasted.
  await page.locator('#remote-menu-toggle').click(); await depth(1);
  await page.locator('#remote-menu-toggle').click(); await depth(0);

  // Levels of the request card, with a dialog on the deepest one.
  await page.locator('[data-remote-request-view="discover"]').click(); await depth(1);
  await page.locator('[data-category-id]').first().click(); await depth(2);
  await page.locator('#remote-request-discover-panel .search-result-item').first().click(); await depth(3);
  for (const [left, seen] of [[2, 'songs'], [1, 'categories'], [0, 'quick']]) {
    await back(); await depth(left);
    assert.equal(await page.evaluate(() => state.remoteRequestView !== 'discover' ? 'quick' : state.categoryBrowseSelectedId ? 'songs' : 'categories'), seen);
  }
  // The camera of a scan: Back and Escape first leave the screen-filling preview, then the dialog.
  await page.evaluate(() => {
    const canvas = document.createElement('canvas'); canvas.width = canvas.height = 64;
    setInterval(() => canvas.getContext('2d').fillRect(0, 0, 64, 64), 50);
    Object.defineProperty(navigator, 'mediaDevices', {configurable: true, value: {getUserMedia: async () => canvas.captureStream(20)}});
    window.dispatchEvent(new Event('remote-rescan'));
  });
  const preview = page.locator('#remote-rescan-view'), small = await preview.boundingBox();
  for (const leave of [back, () => page.keyboard.press('Escape'), () => page.evaluate(() => closeTopRemoteLayer())]) {
    await page.locator('#remote-rescan-expand').click(); await depth(2);
    assert.deepEqual(await preview.boundingBox(), {x: 0, y: 0, width: 390, height: 844});
    await leave(); await depth(1);
    assert.deepEqual([await preview.boundingBox(), await page.locator('#remote-rescan-dialog').evaluate(node => node.open)], [small, true]);
  }
  await back(); await depth(0);
  assert.equal(await page.locator('#remote-rescan-dialog').evaluate(node => node.open), false);

  // From the deepest level straight to another tab: no entry is left over.
  await page.locator('[data-remote-request-view="discover"]').click(); await page.locator('[data-category-id]').first().click(); await depth(2);
  await page.locator('#remote-request-secondary-back').click(); await depth(0);
  assert.equal(await page.evaluate(() => window.__same), true, 'one document all along');
  await page.goBack();
  assert.equal(new URL(page.url()).pathname, '/pic/icon.png', 'nothing open: Back leaves');
  assert.deepEqual(errors, []);
});
