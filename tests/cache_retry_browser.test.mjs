import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {chromium} from 'playwright';

const app = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
const remote = readFileSync(new URL('../static/remote.js', import.meta.url), 'utf8');
const notice = readFileSync(new URL('../static/content-notice.js', import.meta.url), 'utf8');
function section(start, end, source = app) {
  const first = source.indexOf(start);
  const last = source.indexOf(end, first);
  assert.ok(first >= 0 && last > first);
  return source.slice(first, last);
}

test('Host queue retry appears after five idle seconds without a new snapshot', async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  await page.setContent('<style>.hidden{display:none}</style><button class="hidden">Retry</button>');
  await page.addScriptTag({content: notice});
  await page.addScriptTag({content: [
    section('const stalledRetrySeconds', '\n'),
    section('function setClassToggle(', 'function normalizeLanguage('),
    section('function hasDownloadingItems(', 'async function searchGatchaCache('),
    section('function shouldShowRetryButton(', 'function renderHistory('),
    section('async function pollHostState(', 'async function restartHostPlaybackAfterBootstrap('),
    `const item = { id: 'song', item_incarnation_id: 'i-song', cache_status: 'downloading',
        cache_activity_at: 10, cache_progress: 80 };
      const state = { data: { current_item: item }, retryActivityById: {} };
      const elements = {queueCurrentRetry: document.querySelector('button'), playlist: document.body};
      const t = key => key;
      const fetchState = async () => false;
      const restartHostPlaybackAfterBootstrap = async () => {};`,
  ].join('\n')});
  const button = page.getByRole('button', {includeHidden: true});
  const tick = async ms => {
    await page.clock.setFixedTime(new Date(100_000 + ms));
    await page.evaluate(() => pollHostState());
  };
  await tick(0);
  await tick(4999);
  assert.equal(await button.isVisible(), false);
  await tick(5000);
  assert.equal(await button.isVisible(), true);
  assert.equal(await button.getAttribute('data-item-incarnation-id'), 'i-song');
  await page.evaluate(() => { item.cache_message = '重试中'; });
  await tick(6000);
  assert.equal(await button.isVisible(), true, 'a phase-only update is not a byte receipt');
  await page.evaluate(() => { item.cache_activity_at++; });
  await tick(7000);
  assert.equal(await button.isVisible(), false, 'new bytes reset the timer even at the same percent');
  await page.evaluate(() => { item.cache_download_tracks = [{phase: 'validating'}, {phase: 'ready'}]; });
  await tick(15_000);
  assert.equal(await button.isVisible(), false, 'normalization is not a stalled transfer');
  await page.evaluate(() => { item.cache_download_tracks[1].phase = 'downloading'; });
  await tick(16_000);
  await tick(21_000);
  assert.equal(await button.isVisible(), true, 'one stalled download still enables retry');
});

test('Remote queue retry wakes at the deadline without another SSE frame', async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage();
  await page.setContent('<style>.hidden{display:none}</style><div class="queue-item" data-id="song"><button class="queue-retry-button hidden">Retry</button></div>');
  await page.clock.install({time: new Date(100_000)});
  await page.clock.pauseAt(new Date(101_000));
  await page.addScriptTag({content: notice});
  await page.addScriptTag({content: [
    section('function shouldShowRetryButton(', 'function syncCurrentCacheState(', remote),
    section('function renderQueueCacheStatus(', 'function syncQueueItemCacheStatus(', remote),
    `const item = {id: 'song', cache_status: 'downloading', cache_activity_at: 10};
      const state = {data: {playlist: [item]}, retryActivityById: {}};
      const elements = {queueList: document.body};
      const syncCurrentCacheState = () => {};
      const syncQueueItemCacheStatus = syncQueueItemRetryButton;
      renderQueueCacheStatus(state.data.playlist);`,
  ].join('\n')});
  const button = page.getByRole('button', {includeHidden: true});
  await page.clock.runFor(4999);
  assert.equal(await button.isVisible(), false);
  await page.clock.runFor(1);
  assert.equal(await button.isVisible(), true);
  await page.evaluate(() => { item.cache_activity_at++; renderQueueCacheStatus(state.data.playlist); });
  assert.equal(await button.isVisible(), false);
  await page.evaluate(() => { item.cache_download_tracks = [{phase: 'ready'}, {phase: 'validating'}]; });
  await page.clock.runFor(8000);
  assert.equal(await button.isVisible(), false, 'a pending stall timer checks the latest track phases');
});
