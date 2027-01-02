// Local songs after their request, on Host and Remote in both engines: how far their copy
// is, a failed one, the rating, the records, and what a withdrawn LAN right takes away.
// The lists and folders are in local_videos_browser.test.mjs.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {assertEventually, change, openPage, phone, queueItem, settled, startHost, until} from './local_video_browser_support.mjs';

let alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alpha;
before(async () => { if (!skip && !alpha) alpha = await (await import('./native_runtime_artifacts.mjs')).buildNativeAlpha(); }, {timeout: 300000});

for (const engine of [chromium, webkit]) test(`local preparation on the stage and in the queue at 360px, ${engine.name()}`, {skip, timeout: 120000}, async t => {
  const host = await startHost(t, alpha);
  const browser = await engine.launch();
  t.after(() => browser.close());
  for (const remote of [false, true]) for (const language of ['zh', 'en', 'ja']) {
    await t.test(`${remote ? 'LAN Remote' : 'Host'} ${language}`, async t => {
      const {page, errors} = await openPage(t, browser, host, {
        ...phone, viewport: {width: 360, height: 800}, remote, language, reducedMotion: 'reduce',
        platform: remote ? '' : engine === webkit ? 'ios' : 'android',
      });
      t.after(() => assert.deepEqual(errors, []));
      await settled(page);
      await page.evaluate(() => {
        state.eventSource?.close();
        window.pollPreparation = fetchState;
        fetchState = async () => {};
      });
      const start = Date.now();
      await page.clock.install({time: start});
      await page.clock.pauseAt(start + 1000);
      const song = (index, cache_progress, status = 'downloading') => queueItem(index, status, '', {
        cache_progress, cache_activity_at: Date.now() / 1000, selected_audio_variant_id: '', artifact_set_id: '',
      });
      const show = (current_item, playlist = []) => change(page, {patch: {
        current_item, playlist, playback_generation: 10 + Number(current_item.id.split('-')[1]),
        playback_program: {item_id: current_item.id, item_incarnation_id: current_item.item_incarnation_id,
          selected_audio_variant_id: '', artifact_set_id: null},
      }});
      const sample = cache_progress => page.evaluate(async ({remote, cache_progress}) => {
        const previous = state.data;
        const update = item => item.cache_status === 'downloading'
          ? {...item, cache_progress, cache_activity_at: item.cache_activity_at + 1} : item;
        const patch = {current_item: update(previous.current_item), playlist: previous.playlist.map(update),
          state_revision: previous.state_revision + 1};
        // Hold unrelated Host changes (including startup capabilities) fixed.
        Object.assign(window.localVideoFixture.patch, previous, patch);
        if (remote) {
          state.data = {...previous, ...patch};
          renderCacheStatusOnly(previous);
          return true;
        }
        const signature = renderSignatureForData(previous);
        return await window.pollPreparation() && signature === renderSignatureForData(state.data);
      }, {remote, cache_progress});
      const hint = page.locator(remote ? '#current-cache-state .cache-state-text' : '#player-frame .empty-hint');
      const label = {zh: '正在准备', en: 'Loading', ja: '準備中'}[language];
      const fits = node => {
        const box = node.getBoundingClientRect();
        return box.width > 0 && box.left >= 0 && box.right <= innerWidth && node.scrollWidth <= node.clientWidth + 1;
      };
      await show(song(0, 41));
      if (remote) await page.evaluate(() => openPlaybackSheet({animate: false}));
      assert.equal(await hint.textContent(), `${label} 41%`);
      assert.ok(await hint.evaluate(fits), 'the whole percentage fits on the picture or uploader line');
      const first = await hint.elementHandle();
      await show(song(0, 62));
      await show(song(0, 83));
      assert.equal(await hint.textContent(), `${label} 41%`, 'no second paint inside one second');
      await page.clock.runFor(1100);
      assert.equal(await hint.textContent(), `${label} 83%`, 'the last sample reaches the page');
      assert.equal(await hint.evaluate((node, first) => node === first, first), true);
      if (!remote) {
        assert.equal(await page.textContent('#queue-current-tag'), '83%');
        assert.equal(await page.locator('#player-frame .empty-state progress').getAttribute('value'), '83');
        assert.ok(await page.locator('#player-frame .empty-state').evaluate(node => {
          const frame = node.closest('#player-frame').getBoundingClientRect();
          return [...node.children].every(child => {
            const box = child.getBoundingClientRect();
            return box.top >= frame.top && box.bottom <= frame.bottom && box.left >= frame.left && box.right <= frame.right;
          });
        }), 'the whole message and progress bar fit in the stage');
        await page.evaluate(() => {
          elements.playerPanel.classList.add('is-tauri-fullscreen');
          renderCurrentPresentationScene();
        });
      }
      assert.ok(await sample(91), 'progress alone does not invalidate the workspace');
      await page.clock.runFor(1100);
      assert.equal(await hint.textContent(), `${label} 91%`);
      if (!remote) {
        const panel = page.locator('#player-frame .presentation-download-status');
        assert.equal(await panel.locator('.presentation-download-detail').textContent(), `${label} 91%`);
        assert.equal(await panel.locator('progress').getAttribute('value'), '91');
        await page.evaluate(() => {
          elements.playerPanel.classList.remove('is-tauri-fullscreen');
          renderCurrentPresentationScene();
        });
      }
      assert.ok(await sample(98));
      assert.ok(await sample(0));
      assert.equal(await hint.textContent(), label, 'a restarted preparation drops its old percentage immediately');
      assert.ok(await sample(99));
      await show(song(0, 0, 'failed'), [song(1, 32)]);
      assert.doesNotMatch(await hint.textContent(), /%/, 'failure is immediate');
      const row = page.locator(remote ? '.queue-item .queue-state' : '.song-item .song-size-label').first();
      assert.equal(await row.textContent(), '32%');
      assert.ok(await sample(74));
      assert.equal(await row.textContent(), '32%');
      await page.clock.runFor(1100);
      assert.equal(await row.textContent(), '74%');
      assert.doesNotMatch(await hint.textContent(), /%/, 'a late sample cannot undo failure');
      await show(song(2, 0));
      assert.match(await hint.textContent(), new RegExp(label));
      assert.doesNotMatch(await hint.textContent(), /%/);
      if (remote) {
        assert.ok(await page.locator('#current-cache-state.is-preparing').isVisible());
        await show(song(2, 0, 'failed'), [song(3, 0)]);
        assert.ok(await row.evaluate(fits), 'the activity label fits in the LAN queue');
        assert.ok(await row.evaluate(node => {
          const bar = getComputedStyle(node, '::after');
          return bar.animationName === 'none' && Number(bar.opacity) > 0 && Number(bar.opacity) < 1
            && Math.abs(parseFloat(bar.width) - node.clientWidth) <= 1;
        }), 'reduced motion shows a faint full line, not a partial percentage');
        await show(song(2, 0, 'failed'), [song(3, 67)]);
        const limited = {...song(3, 0), cache_activity_at: 0, media_source: {}};
        await change(page, {capability: false, patch: {playlist: [limited]}});
        await page.clock.runFor(1100);
        assert.doesNotMatch(await row.textContent(), /%/, 'a withdrawn grant discards delayed local progress');
        assert.equal(await row.evaluate(node => node.classList.contains('is-preparing')), false);
      } else {
        assert.equal(await page.locator('#player-frame .empty-state progress:indeterminate').count(), 1);
        await page.evaluate(() => document.querySelector('[data-android-page="queue"]').click());
        await page.clock.runFor(500);
        assert.ok(await page.locator('#queue-current-tag').evaluate(fits));
      }
    });
  }
});

test('local preparation leaves a desktop queue drag in place until release', {skip}, async t => {
  const host = await startHost(t, alpha);
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const {page, errors} = await openPage(t, browser, host, {reducedMotion: 'reduce'});
  t.after(() => assert.deepEqual(errors, []));
  await settled(page);
  await page.evaluate(() => { state.eventSource?.close(); fetchState = async () => {}; });
  const start = Date.now();
  await page.clock.install({time: start});
  await page.clock.pauseAt(start + 1000);
  const show = cache_progress => change(page, {patch: {
    playlist: [queueItem(1, 'downloading', '', {cache_progress}), queueItem(2, 'queued')],
  }});
  await show(32);
  const rows = page.locator('.song-item');
  const handle = rows.first().locator('[data-drag-handle]');
  const label = rows.first().locator('.song-size-label');
  const original = await label.elementHandle();
  await handle.dispatchEvent('dragstart');
  await rows.nth(1).dispatchEvent('dragover');
  await show(74);
  await page.clock.runFor(1100);
  assert.deepEqual(await page.evaluate(() => [state.dragItemId, state.dragTargetId]), ['local-1', 'local-2']);
  assert.equal(await label.textContent(), '32%');
  assert.ok(await label.evaluate((node, first) => node === first, original));
  await handle.dispatchEvent('dragend');
  assert.equal(await page.evaluate(() => state.dragItemId), '');
  assert.equal(await label.textContent(), '74%', 'release paints the latest sample');
});

// What stands in the page although it carries `hidden`.
const shownThoughHidden = page => page.evaluate(() => [...document.querySelectorAll('[hidden]')]
  .filter(node => node.getClientRects().length).map(node => node.id || node.className || node.tagName));

for (const engine of [chromium, webkit]) for (const remote of [false, true]) test(`local songs in use, ${engine.name()} ${remote ? 'Remote' : 'Host'}`, {skip, timeout: 420000, concurrency: 4}, async t => {
  const host = await startHost(t, alpha);
  await host.api('/api/session-users/add', {name: '小林'});
  const browser = await engine.launch();
  t.after(() => browser.close());
  const cases = [];
  const run = (name, body) => cases.push(t.test(name, {timeout: 90000}, body));
  const client = remote ? 'Remote' : 'Host';
  const open = async (t, options) => {
    const opened = await openPage(t, browser, host, {remote, reducedMotion: 'reduce', ...(remote ? phone : {}), ...options});
    t.after(() => assert.deepEqual(opened.errors, []));
    opened.page.setDefaultTimeout(9000);
    return opened.page;
  };

  run(`${client}: a Host without the lists keeps local songs in its records and offers no request for them`, async t => {
    const page = await open(t);
    const record = {...queueItem(7, 'ready'), key: 'local:host:7', request_count: 1, requested_at: 1};
    await change(page, {patch: {history: [record]}});
    if (remote) await page.locator('#history-view-button').click();
    else await page.evaluate(() => activateHostWorkspace('history'));
    await settled(page);
    const row = page.locator('li, .history-item').filter({has: page.locator('.history-count')});
    assert.match(await row.textContent(), new RegExp(record.title));
    const toggle = row.locator('[data-action="toggle-menu"]');
    if (!remote && await toggle.isVisible()) { await toggle.click(); await settled(page); }
    const actions = await row.locator('button[data-action]').evaluateAll(nodes => nodes.filter(node => node.getClientRects().length).map(node => node.dataset.action));
    assert.deepEqual(actions.filter(action => !['toggle-menu', 'history-remove'].includes(action)), []);
    if (remote) assert.deepEqual(actions, []);
    assert.deepEqual(await shownThoughHidden(page), []);
  });

  run(`${client}: a local song has no rating, the Bilibili song before it still has`, async t => {
    const page = await open(t), sent = [];
    await page.route('**/api/rating/**', route => { if (!route.request().url().endsWith('/log')) sent.push([new URL(route.request().url()).pathname, route.request().postDataJSON()]); return route.fulfill({json: {ok: true, data: {}}}); });
    const before = {item_id: 'before', id: 'before', bvid: 'BV1xx411c7mD', display_title: '前一首', title: '前一首', owner_name: '某人', requester_name: '小林', threshold_reached: true};
    const button = page.locator('#open-rating-button'), dialog = page.locator('.rating-card').filter({visible: true});
    await change(page, {patch: {current_item: queueItem(0, 'ready'), session_played: [], capabilities: {}}});
    if (remote) await page.evaluate(() => openPlaybackSheet({animate: false}));
    else await page.evaluate(() => activateHostWorkspace('queue'));
    await settled(page);
    assert.equal(await button.isVisible(), true, 'the way to the rating stays');
    assert.equal(await dialog.count(), 0, 'nothing opens by itself');
    assert.equal(await button.isDisabled(), true, 'neither song takes a rating');
    assert.equal(await button.getAttribute('title'), '只有 Bilibili 的视频可以评分。');
    await button.click({force: true}); await settled(page);
    assert.equal(await dialog.count(), 0);
    await change(page, {patch: {session_played: [{...queueItem(1, 'ready'), item_id: 'before', id: 'before', threshold_reached: true}]}}); await settled(page);
    assert.equal(await button.isDisabled(), true, 'a local song before it takes none either');
    assert.deepEqual(sent, [], 'a local song gives no stars');
    await change(page, {patch: {session_played: [before]}}); await settled(page);
    assert.equal(await dialog.count(), 0);
    assert.equal(await button.isDisabled(), false, 'the song before takes one');
    await button.click(); await dialog.waitFor(); await settled(page);
    assert.equal(await dialog.locator('[data-rating-tab="previous"]').getAttribute('aria-selected'), 'true', 'it begins at the song that takes a rating');
    assert.equal(await dialog.locator('[data-rating-tab="current"]').isDisabled(), true);
    assert.equal(await dialog.locator('.rating-stars').isVisible(), true);
    assert.deepEqual(await shownThoughHidden(page), []);
    assert.match(await dialog.textContent(), /前一首/);
    await dialog.locator('[data-rating-score="4"]').click();
    await dialog.locator('[data-rating-submit]').click();
    await assertEventually(() => sent.length > 0);
    const [path, body] = sent.find(([path]) => path.endsWith('/submit'));
    assert.deepEqual([path, body.bvid, body.score ?? body.rating], ['/api/rating/submit', before.bvid, 4]);
  });

  for (const [language, retry, download] of [['zh', '重新准备', /下载/], ['en', 'Retry', /download/i], ['ja', '再試行', /ダウンロード/]])
    run(`${client}: a failed local song is prepared again, never downloaded (${language})`, async t => {
      const page = await open(t, {language});
      // The phone layout takes its language from the Host, which this page shares with others.
      await until(page, language => state.language === language, language);
      await change(page, {patch: {current_item: queueItem(0, 'failed', 'unsupported_codec'), playlist: [queueItem(1, 'failed', 'no_audio'), queueItem(2, 'downloading')]}});
      const words = () => page.evaluate(() => [...document.body.querySelectorAll('*')].filter(node => node.getClientRects().length).flatMap(node =>
        [...[...node.childNodes].filter(child => child.nodeType === 3).map(child => child.data), node.title, node.getAttribute('aria-label')]).map(text => String(text || '').trim()).filter(Boolean));
      const check = async () => { await settled(page); const all = await words(); assert.deepEqual(all.filter(text => download.test(text)), []); return all; };
      if (remote) {
        await page.locator('#queue-view-button').click();
        assert.ok((await check()).includes(retry), 'the button in the queue');
        assert.equal(await page.locator('.queue-retry-button').filter({visible: true}).first().getAttribute('aria-label'), retry);
        await page.evaluate(() => openPlaybackSheet({animate: false})); await check();
        assert.equal(await page.locator('#current-cache-retry').getAttribute('title'), retry);
        await page.locator('#current-cache-retry').click(); await settled(page);
        assert.ok((await check()).includes(retry), 'and its question');
      } else {
        await page.evaluate(() => activateHostWorkspace('queue'));
        assert.ok((await check()).includes(retry));
        assert.equal(await page.locator('#queue-current-retry').getAttribute('aria-label'), retry);
        assert.equal(await page.locator('.song-retry-button').filter({visible: true}).first().getAttribute('title'), retry);
        assert.equal(await page.locator('#current-cache-retry-button').evaluate(node => node.textContent.trim()), retry, 'the button in the repair settings');
      }
    });
  await Promise.all(cases);
});

// Deliver in the order chosen by the test, even if the page discarded an
// in-flight request. No latency or network scheduler assumptions.
async function hold(page, path, answer) {
  const entered = Promise.withResolvers(), released = Promise.withResolvers(), done = Promise.withResolvers();
  await page.route(path, async route => {
    entered.resolve();
    await released.promise;
    try { await route.fulfill(answer); } catch { /* the page detached the resource */ }
    done.resolve();
  }, {times: 1});
  return {entered: entered.promise, release() { released.resolve(); return done.promise; }};
}

for (const engine of [chromium, webkit]) test(`a changed LAN right takes back the played sessions of the export, ${engine.name()}`, {skip, timeout: 90000}, async t => {
  const host = await startHost(t, alpha);
  const browser = await engine.launch();
  t.after(() => browser.close());
  const {page, errors} = await openPage(t, browser, host, {remote: true, ...phone, reducedMotion: 'reduce'});
  page.setDefaultTimeout(9000);
  await page.evaluate(() => {
    closeEventStream();
    window.pushLocalGrant = (enabled, mark = enabled ? 'open' : 'restricted', available = enabled) => {
      localVideoFixture.capability = available;
      const next = {...state.data, state_revision: currentStateRevision() + 1,
        played_stats_revision: mark, capabilities: {...state.data.capabilities, local_videos: available ? 1 : undefined}};
      if (enabled) delete next.played_export_preview;
      else next.played_export_preview = {count: 0, titles: []};
      return applyStateSnapshot(next);
    };
    pushLocalGrant(true);
  });
  const old = await hold(page, '**/api/played-sessions', {json: {ok: true, data: [{id: 'played-local.json', started_at: 10}]}});
  await page.evaluate(() => openHistoryExportDialog());
  await old.entered;
  let requests = 0;
  await page.route('**/api/played-sessions', route => {
    requests++;
    return route.fulfill({json: {ok: true, data: [{id: 'played-other.json', started_at: 5}]}});
  });
  await page.evaluate(() => pushLocalGrant(false));
  await old.release();
  await page.locator('#history-export-source option[value="played-other.json"]').waitFor({state: 'attached'});
  assert.deepEqual(await page.locator('#history-export-source optgroup option').evaluateAll(items => items.map(i => i.value)), ['played-other.json']);
  // No local plays: identical report marks, same archive, no new read.
  await page.selectOption('#history-export-source', 'played-other.json');
  assert.equal(await page.evaluate(() => {
    pushLocalGrant(true, 'restricted');
    pushLocalGrant(false, 'restricted');
    return elements.historyExportSource.value;
  }), 'played-other.json');
  assert.equal(requests, 1);
  // Even without a usable decoder (both tabs hidden) the Host can reopen
  // saved records. Losing that access must invalidate all old options.
  const oldOptions = await hold(page, '**/api/played-sessions', {json: {ok: true, data: [{id: 'played-local.json'}]}});
  await page.evaluate(() => pushLocalGrant(true, 'open', false));
  await oldOptions.entered;
  await oldOptions.release();
  const local = page.locator('#history-export-source option[value="played-local.json"]');
  await local.waitFor({state:'attached'});
  await page.evaluate(() => pushLocalGrant(false));
  assert.equal(await local.count(), 0);
  assert.deepEqual(errors, []);
});
