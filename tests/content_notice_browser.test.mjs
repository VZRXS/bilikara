// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Restricted-video reasons on the real Host and Remote pages. Replies and queue
// states are injected; nothing contacts a video platform.
import assert from 'node:assert/strict';
import {describe, test} from 'node:test';
import {existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import http from 'node:http';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {localSignaling} from './local_signaling_fixture.mjs';
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';

const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
const shots = process.env.BILIKARA_TEST_SCREENSHOTS;
const VIDEO = 'https://www.bilibili.com/video/BV1xx411c7mD', SERIES = 'https://www.bilibili.com/bangumi/play/ep1';
const words = {
  zh: {gone: /不存在或不可见/, later: /恢复后会自动继续/, paid: /付费或会员内容/, open: '在官方打开', remove: /可以从队列删除/, first: /只会播放第一段/, wait: /还没检查完/, skipped: /已跳过/, report: /缓存失败|下载失败/},
  en: {gone: /unavailable or private/, later: /resume automatically/, paid: /paid or members-only/i, open: 'Open official page', remove: /remove it from the queue/, first: /first segment/, wait: /still being checked/, skipped: /Skipped/, report: /failed/i},
  ja: {gone: /存在しないか非公開/, later: /自動で再開/, paid: /有料・会員限定コンテンツ/, open: '公式ページで開く', remove: /キューから削除/, first: /最初のパート/, wait: /確認中/, skipped: /スキップ/, report: /キャッシュ.*失敗|ダウンロードできません/},
};
const song = (id, cache_status, content, cache_message = content?.code || '') => ({id, item_incarnation_id: `${id}-1`,
  display_title: `歌曲 ${id}`, title: `歌曲 ${id}`, requester_name: 'Singer', cache_status, cache_message, cover_url: '',
  bvid: 'BV1xx411c7mD', original_url: VIDEO, content: content && {interactive: false, code: null, official_url: null, ...content}});
const queue = [
  song('paid', 'failed', {code: 'content_paid', official_url: VIDEO}),
  song('series', 'pending', {code: 'content_series', official_url: SERIES}),
  song('unsafe', 'failed', {code: 'content_course', official_url: 'https://evil.test/video/av1'}),
  song('short', 'failed', {code: 'content_duration_mismatch', official_url: VIDEO}),
  song('nomedia', 'failed', {code: 'content_no_media', official_url: VIDEO}),
  song('youtube', 'failed', {code: 'content_youtube_restricted', official_url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ'}),
  song('again', 'downloading', {code: 'content_no_media', official_url: VIDEO}, '缓存中 20%'),
  song('durl', 'failed', {}, 'P2 [durl_missing] no separate audio'),
  song('other', 'failed', {}, 'socket closed'),
  song('gone', 'failed', {}, 'video_unavailable'),
  song('later', 'pending', {}, 'video_check_deferred'),
  song('interactive', 'ready', {interactive: true}, '已缓存'),
  song('playable', 'ready', {code: 'content_vip', official_url: VIDEO}, '已缓存'),
];

async function open(t, remote, {engine = chromium, ...options} = {}) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-content-notice-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  host = await RunningHost.start(binary, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await engine.launch(engine === chromium ? {executablePath: process.env.BILIKARA_BROWSER_EXECUTABLE} : {});
  const context = await browser.newContext({viewport: {width: 1280, height: 800}, reducedMotion: 'reduce', locale: 'zh-CN', ...options});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [], popups = [];
  page.on('pageerror', error => errors.push(error.stack || error.message));
  context.on('page', popup => popups.push(popup));
  t.after(() => assert.deepEqual(errors, []));
  await page.route('**/api/catalog/upload', route => route.fulfill({json: {ok: true, data: {enabled: true, informed: true}}}));
  // Both engines take the lower safe area from a variable that a test can set.
  await page.route('**/*.css*', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()).replace(/env\(safe-area-inset-bottom(?:,\s*0px)?\)/g, 'var(--fixture-safe-bottom, 0px)')});
  });
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length);
  if (remote) {
    await page.locator('#remote-identity-input').fill('Notice phone');
    await page.locator('#remote-identity-submit').click();
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  // The injected queue stays put: no server snapshot replaces it.
  await page.evaluate(() => {
    state.eventSource?.close();
    globalThis.fetchState = async () => {};
    globalThis.inject = (current, playlist) => {
      const revision = (state.data.state_revision ?? state.data.revision ?? 0) + 1;
      state.data = {...state.data, current_item: current, playlist, ...(state.data.state_revision === undefined ? {revision} : {state_revision: revision})};
      render();
    };
  });
  return {page, host, context, popups};
}

const settle = page => page.evaluate(async () => {
  await document.fonts.ready;
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
});
async function shot(page, name) {
  if (!shots) return;
  mkdirSync(shots, {recursive: true});
  await page.screenshot({path: path.join(shots, name + '.png')});
}
const appearance = (page, language, theme) => page.evaluate(([language, theme]) => { setLanguage(language); applyTheme(theme); }, [language, theme]);

// Text and controls stay inside the row and the viewport, with readable links.
async function checkRows(page, selector, remote) {
  return page.evaluate(([selector, remote]) => {
    const luminance = rgb => rgb.slice(0, 3).map(v => v / 255).reduce((sum, v, i) => sum + [.2126, .7152, .0722][i] * (v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4), 0);
    const probe = Object.assign(document.createElement('canvas'), {width: 1, height: 1}).getContext('2d', {willReadFrequently: true});
    const backdrop = node => {
      const layers = [];
      for (let n = node; n; n = n.parentElement) layers.push(getComputedStyle(n).backgroundColor);
      probe.fillStyle = document.documentElement.dataset.theme === 'light' ? '#fff' : '#111'; probe.fillRect(0, 0, 1, 1);
      for (const color of layers.reverse()) { probe.fillStyle = color; probe.fillRect(0, 0, 1, 1); }
      return [...probe.getImageData(0, 0, 1, 1).data];
    };
    const colorOf = value => { probe.clearRect(0, 0, 1, 1); probe.fillStyle = value; probe.fillRect(0, 0, 1, 1); return [...probe.getImageData(0, 0, 1, 1).data]; };
    return [...document.querySelectorAll(selector)].map(row => {
      const note = row.querySelector(remote ? '.queue-note' : '.song-note'), link = note.querySelector('a');
      const box = note.getBoundingClientRect(), rowBox = row.getBoundingClientRect(), shown = note.getClientRects().length > 0;
      const retry = row.querySelector('[data-action="retry-cache"]');
      let contrast = 21;
      if (link) {
        const [a, b] = [luminance(backdrop(link)), luminance(colorOf(getComputedStyle(link).color))].sort((x, y) => y - x);
        contrast = (a + .05) / (b + .05);
      }
      const badge = row.querySelector('.song-progress-badge'), state = row.querySelector(remote ? '.queue-state' : '.song-size-label');
      return {id: row.dataset.id, state: state.textContent, words: [t('contentGate.state'), t('status.failed'), t('status.pendingCache'), t('status.waiting'), t('status.queued')],
        stateFits: state.scrollWidth <= Math.max(state.clientWidth, state.offsetWidth) + 1 && state.getBoundingClientRect().right <= row.querySelector(remote ? '.queue-title' : '.song-title').getBoundingClientRect().left - 3,
        cross: !badge || (row.querySelector('.song-badge-error').getClientRects().length > 0 && getComputedStyle(row.querySelector('.song-badge-error')).opacity !== '0'), number: !badge || row.querySelector('.song-index-label').getClientRects().length > 0,
        shown, text: shown ? note.textContent : '', href: link?.href || '', link: link?.textContent || '',
        retry: retry.getClientRects().length > 0, remove: Boolean(row.querySelector('[data-action="remove"]')), contrast,
        fits: !shown || (note.scrollWidth <= note.clientWidth + 1 && note.scrollHeight <= note.clientHeight + 1
          && box.left >= rowBox.left - .5 && box.right <= rowBox.right + .5 && box.bottom <= rowBox.bottom + .5 && rowBox.right <= innerWidth + .5)};
    });
  }, [selector, remote]);
}

// The badge and its caption never contradict a song's own explanation.
function assertStates(row, remote, label) {
  for (const id of ['paid', 'series', 'unsafe']) {
    const [unplayable] = row[id].words;
    assert.equal(row[id].state, unplayable, `${label} ${id} caption`);
    assert.ok(row[id].cross && row[id].stateFits && (remote || !row[id].number), `${label} ${id} badge ${JSON.stringify(row[id])}`);
  }
  for (const entry of Object.values(row)) assert.ok(entry.state, `${label} ${entry.id} has a caption`);
  for (const id of ['short', 'gone']) assert.equal(row[id].state, row[id].words[1], `${label} ${id} can be retried`);
  for (const id of ['later', 'interactive', 'playable', 'again']) if (row[id]) {
    assert.ok(!row[id].words.slice(0, 2).includes(row[id].state) && (remote || !row[id].cross), `${label} ${id} is no failure ${JSON.stringify(row[id])}`);
  }
}

function assertRows(rows, language, label, remote) {
  const row = Object.fromEntries(rows.map(entry => [entry.id, entry])), copy = words[language];
  assert.equal(rows.length, queue.length, label);
  assertStates(row, remote, label);
  for (const entry of rows) {
    assert.ok(entry.fits, `${label} ${entry.id} fits its row`);
    assert.ok(entry.contrast >= 4.5, `${label} ${entry.id} link contrast ${entry.contrast}`);
    assert.doesNotMatch(entry.text, /content_|video_|durl_missing|contentGate/, label);
    assert.ok(entry.remove, `${entry.id} can be removed`);
  }
  assert.match(row.paid.text, copy.paid);
  assert.match(row.paid.text, copy.remove);
  assert.deepEqual([row.paid.href, row.paid.link, row.series.href, row.unsafe.href], [VIDEO, copy.open, SERIES, '']);
  for (const id of ['paid', 'series', 'unsafe']) assert.equal(row[id].retry, false, `${label} ${id} offers no retry`);
  for (const id of ['short', 'nomedia', 'youtube', 'durl', 'gone']) assert.equal(row[id].retry, true, `${label} ${id} can be retried`);
  assert.match(row.durl.text, /P2/);
  assert.ok(row.other.retry && copy.report.test(row.other.text), `${label} an ordinary failure keeps the cache message: ${row.other.text}`);
  assert.match(row.gone.text, copy.gone);
  assert.match(row.later.text, copy.later);
  assert.deepEqual([row.gone.href, row.later.href, row.later.retry], ['', '', false], 'neither ordinary state is a restriction');
  assert.doesNotMatch(row.again.text, copy.paid);
  assert.equal(row.again.href, '', 'progress replaces the old reason');
  assert.match(row.interactive.text, copy.first);
  assert.equal(row.playable.text, '', 'a playable song shows no reason');
}

const matrix = [];
for (const language of ['zh', 'en', 'ja']) for (const theme of ['light', 'dark', 'blue']) matrix.push([language, theme]);
const sizes = [[360, 740], [700, 700], [1440, 900]];

describe('restricted video notices', {concurrency: 4}, () => {
for (const remote of [false, true]) {
  const client = remote ? 'Remote' : 'Host';
  test(`${client} explains restricted queue songs in every language, width and theme`, {timeout: 180000}, async t => {
    const {page} = await open(t, remote);
    const selector = remote ? '#queue-list .queue-item' : '#playlist .song-item';
    for (const [width, height] of sizes) {
      await page.setViewportSize({width, height});
      if (!remote) await page.evaluate(() => activateHostWorkspace('queue'));
      await page.evaluate(([current, playlist]) => inject(current, playlist), [song('now', 'failed', {code: 'content_vip', official_url: VIDEO}), queue]);
      for (const [language, theme] of matrix) {
        const label = `${client} ${width} ${language} ${theme}`;
        await appearance(page, language, theme);
        await settle(page);
        assertRows(await checkRows(page, selector, remote), language, label, remote);
        const current = await page.evaluate(remote => {
          const node = remote ? document.querySelector('#current-cache-state') : document.querySelector('#queue-current-cache-detail');
          const link = node.querySelector('a'), box = node.getBoundingClientRect();
          return {text: node.textContent, href: link?.href, height: box.height, overflow: document.documentElement.scrollWidth - innerWidth,
            retry: remote ? !node.querySelector('#current-cache-retry').classList.contains('hidden') : !document.querySelector('#queue-current-retry')?.classList.contains('hidden')};
        }, remote);
        assert.match(current.text, words[language].paid, label);
        assert.equal(current.href, VIDEO, label);
        assert.equal(current.retry, false, `${label}: the current restricted song offers no retry`);
        assert.ok(current.overflow <= 0, `${label} page overflow ${current.overflow}`);
        if (remote && current.height) assert.equal(current.height, 20, 'the current-song line keeps its height');
        if (theme === 'light' || language === 'ja') await shot(page, `${client}-queue-${width}-${language}-${theme}`);
      }
    }
  });

  test(`${client} explains a rejected request, keeps an unfinished check apart and links safely`, {timeout: 120000}, async t => {
    const {page, popups} = await open(t, remote);
    let reply = {};
    await page.route('**/api/playlist/add', route => route.fulfill({status: reply.status || 400, json: reply.body}));
    const reject = async (code, official_url, status) => {
      reply = {status, body: {ok: false, code, error: code === 'content_check_timeout' ? '视频检查超时，请重试' : code, official_url}};
      await page.evaluate(remote => remote ? addByUrl('BV1xx411c7mD') : handleAddByUrl('BV1xx411c7mD', 'tail', null), remote);
      await settle(page);
      return page.evaluate(() => {
        const toast = document.querySelector('#app-toast'), link = toast.querySelector('a'), box = toast.getBoundingClientRect();
        return {text: toast.textContent.trim(), error: toast.classList.contains('is-error'), hidden: toast.classList.contains('hidden'), href: link?.href || '',
          target: link?.target, rel: link?.rel, inside: box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight,
          clipped: toast.scrollWidth > toast.clientWidth + 1, radius: getComputedStyle(toast).borderTopLeftRadius};
      });
    };
    await page.evaluate(remote => { if (!remote) state.selectedRequesterName = 'Singer'; }, remote);
    for (const [width, height] of sizes) {
      await page.setViewportSize({width, height});
      // Colors do not change with width, so the themes are measured on the narrowest page.
      for (const [language, theme] of matrix.filter(([, theme]) => theme === 'light' || width === 360)) {
        await appearance(page, language, theme);
        const label = `${client} toast ${width} ${language} ${theme}`;
        const toast = await reject('content_series', SERIES);
        assert.ok(toast.error && !toast.hidden && toast.inside && !toast.clipped, `${label} ${JSON.stringify(toast)}`);
        assert.doesNotMatch(toast.text, /content_/);
        assert.deepEqual([toast.href, toast.target, toast.rel, toast.radius], [SERIES, '_blank', 'noopener noreferrer', '18px']);
        if (language !== 'zh' || theme === 'light') await shot(page, `${client}-toast-${width}-${language}-${theme}`);
      }
    }
    await appearance(page, 'zh', 'light');
    for (const unsafe of ['https://evil.test/video/av1', 'http://www.bilibili.com/video/av1', 'https://a@www.bilibili.com/video/av1', undefined])
      assert.equal((await reject('content_paid', unsafe)).href, '', String(unsafe));
    const wait = await reject('content_check_timeout', VIDEO, 503);
    assert.match(wait.text, words.zh.wait);
    assert.deepEqual([wait.error, wait.href], [false, ''], 'an unfinished check is no restriction');

    // Keyboard: the link shows focus, Escape hides the toast and returns focus.
    await reject('content_paid', VIDEO);
    const focus = await page.evaluate(() => {
      const from = [...document.querySelectorAll('button')].find(node => node.getClientRects().length && !node.disabled);
      from.focus();
      const link = document.querySelector('#app-toast a');
      link.focus();
      window.fixtureOrigin = from;
      return {active: document.activeElement === link, held: BilikaraContentNotice.holdsToast(document.querySelector('#app-toast'))};
    });
    assert.deepEqual(focus, {active: true, held: true}, 'a focused link keeps its toast');
    await page.keyboard.press('Escape');
    assert.deepEqual(await page.evaluate(() => [document.querySelector('#app-toast').classList.contains('hidden'), document.activeElement === window.fixtureOrigin]), [true, true]);

    // Opening never navigates the page itself.
    const before = page.url();
    if (remote) {
      await reject('content_paid', VIDEO);
      const popup = page.waitForEvent('popup');
      await page.locator('#app-toast a').click();
      await popup;
    } else {
      await page.evaluate(() => {
        window.fixtureOpened = [];
        window.BilikaraDesktopPlatform = {openExternal: url => new Promise(resolve => { fixtureOpened.push(['desktop', url]); window.fixtureRelease = resolve; })};
        window.BilikaraAndroidPlatform = window.BilikaraIosPlatform = Object.fromEntries(['openBilibiliVideo', 'openQrWebLink']
          .map(name => [name, async url => { fixtureOpened.push([name, url]); return {opened: true}; }]));
      });
      const click = async (platform, url) => {
        await page.evaluate(platform => { document.documentElement.dataset.hostPlatform = platform; document.documentElement.dataset.nativeHost = 'true'; }, platform);
        await reject('content_paid', url);
        await page.locator('#app-toast a').click();
      };
      await click('desktop', SERIES);
      assert.equal(await page.locator('#app-toast a').getAttribute('aria-busy'), 'true');
      await page.locator('#app-toast a').click({force: true});
      await page.evaluate(() => fixtureRelease());
      await page.waitForFunction(() => !document.querySelector('#app-toast a')?.hasAttribute('aria-busy'));
      for (const platform of ['android', 'ios']) { await click(platform, VIDEO); await click(platform, SERIES); }
      assert.deepEqual(await page.evaluate(() => fixtureOpened), [['desktop', SERIES],
        ['openBilibiliVideo', VIDEO], ['openQrWebLink', SERIES], ['openBilibiliVideo', VIDEO], ['openQrWebLink', SERIES]]);
      assert.equal(popups.length, 0, 'the Host never opens a page in its own WebView');
    }
    assert.equal(page.url(), before);
  });
}

// Whatever a cache job reports, only translated and current explanations are shown.
test('content failures respect the current attempt and keep existing cache labels', {timeout: 120000}, async t => {
  const secret = 'C:/private/a.mp4?token=FAKE';
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote);
    if (!remote) await page.evaluate(() => activateHostWorkspace('queue'));
    const leaks = () => page.evaluate(() => {
      const found = [], bad = /FAKE|private|content_|durl_|video_un/;
      for (const node of document.querySelectorAll('body *')) {
        if (node.matches('script, style, template')) continue;
        const own = [...node.childNodes].filter(child => child.nodeType === 3).map(child => child.data).join('');
        for (const value of [own, node.title, ...['aria-label', 'aria-description', 'aria-valuetext', 'alt'].map(name => node.getAttribute(name))])
          if (typeof value === 'string' && bad.test(value)) found.push(`${node.id || node.className}: ${value}`);
      }
      return found;
    });
    const stage = () => page.evaluate(() => { if (typeof renderPreparingHostPlaybackState === 'function') renderPreparingHostPlaybackState(state.data.current_item); });
    for (const language of ['zh', 'en', 'ja']) {
      await appearance(page, language, 'light');
      for (const [status, message] of [['failed', `缓存失败: ${secret}`], ['failed', `P2 [durl_private] ${secret}`], ['failed', secret], ['pending', 'video_unavailable'], ['downloading', 'content_paid']]) {
        await page.evaluate(([current, playlist]) => inject(current, playlist), [song('now', status, {}, message), [song('row', status, {}, message)]]);
        await stage();
        await settle(page);
        assert.deepEqual(await leaks(), [], `${language} ${status} ${message}`);
        if (status === 'failed') {
          const said = await page.evaluate(() => ({help: t('cache.reason.general'), stage: [t('player.cacheFailed'), t('cache.reason.general')],
            rows: [...document.querySelectorAll('[data-content-notice]')].map(node => node.textContent).filter(Boolean),
            seen: [...document.querySelectorAll('#player-frame .empty-state:not(.is-idle) > p')].map(node => node.textContent)}));
          assert.ok(said.rows.length > 0 && said.rows.every(text => text === said.help), `${language} rows say what to do: ${said.rows}`);
          if (!remote) assert.deepEqual(said.seen, said.stage, `${language} the stage adds the next step to its headline`);
        }
      }
      // A failure reported by an earlier attempt says nothing about this one.
      const old = await page.evaluate(() => t('contentGate.noMedia'));
      for (const status of ['downloading', 'pending']) {
        await page.evaluate(([current, playlist]) => inject(current, playlist), [song('now', status, {code: 'content_no_media', official_url: VIDEO}), [song('row', status, {code: 'content_no_media', official_url: VIDEO})]]);
        await stage();
        await settle(page);
        assert.deepEqual([await leaks(), (await page.locator('body').textContent()).split(old).length - 1, await page.locator('.content-notice-link').count()], [[], 0, 0], `${language} ${status} shows no old failure`);
      }
      // Structured tracks are read before the message, on the stage and on the
      // audience screen. Keep the existing track labels and locale spacing.
      if (!remote) {
        const tracks = [['视频轨P1', 12, 100], ['音轨P2', 40, 100], ['音轨P3（校验中）', 1, 2]].map(([label, current_bytes, target_bytes], order) => ({label, order, current_bytes, target_bytes, phase: 'downloading'}));
        await page.evaluate(current => inject(current, []), {...song('now', 'downloading', {}, 'unlisted'), cache_download_tracks: tracks});
        await stage();
        await settle(page);
        const seen = await page.evaluate(() => ({hint: document.querySelector('#player-frame .empty-hint').textContent, scene: currentPresentationScene().displayMetadata.cacheDetail,
          expected: `${t('cache.total')}${t('cache.colon')}53 B / 202 B\n${BilikaraPartSelector.cacheTrackLabel('视频轨P1')}${t('cache.colon')}12\u00a0B / 100\u00a0B\n${BilikaraPartSelector.cacheTrackLabel('音轨P2')}${t('cache.colon')}40\u00a0B / 100\u00a0B\n${BilikaraPartSelector.cacheTrackLabel('音轨P3（校验中）')}${t('cache.colon')}1\u00a0B / 2\u00a0B`}));
        assert.deepEqual([seen.hint, seen.scene], [seen.expected, seen.expected], language);
        assert.deepEqual(await leaks(), [], `${language} structured track labels`);
      }
      // Separate tracks fail beside a song that keeps playing.
      const current = {...song('now', 'ready', {}, '已缓存'), selected_pages: [1], selected_parts: ['一'], selected_cids: [1], available_pages: [1, 2], available_parts: ['一', '二'], available_cids: [1, 2], video_page: 1, page: 1,
        audio_variants: [{id: 'a', label: '一', page: 1, audio_url: '/media/a.m4s'}]};
      const seen = await page.evaluate(([current, language, secret]) => {
        state.data = {...state.data, current_item: current};
        const row = document.body.appendChild(document.createElement('div')), button = row.appendChild(document.createElement('button')), said = [];
        button.className = 'audio-variant-button';
        Object.assign(button.dataset, {itemId: current.id, page: '2'});
        button.innerHTML = '<span class="audio-variant-button-text">二</span>';
        const paint = (message, attempt) => BilikaraPartSelector.paintProgress([row], {audio_supplements: {[current.id]: {item_incarnation_id: current.item_incarnation_id, status: 'failed', page: 2, message, cache_attempt_token: language + attempt}}}, current, false, (message, isError = true) => {
          const toast = document.querySelector('#app-toast'), timer = window.setTimeout, waits = [];
          window.setTimeout = (run, wait) => { waits.push(wait); return timer(run, wait); };
          try { setAppMessage(message, isError); } finally { window.setTimeout = timer; }
          const text = (toast.querySelector('#remote-toast-message') || toast).textContent;
          said.push([text, toast.classList.contains('is-error'), waits.includes(Math.max(8000, BilikaraPartSelector.toastTime(text, true)))]);
        });
        const labels = [];
        for (const [index, message] of [secret, 'content_no_media', 'P2 [durl_codec] ' + secret].entries()) { paint(message, index); labels.push([button.title, button.getAttribute('aria-description')]); }
        row.remove();
        return {said, labels, expected: [t('cache.reason.general'), t('contentGate.noMedia'), t('cache.durl_codec', {page: 2})]};
      }, [current, language, secret]);
      await page.evaluate(() => inject(null, []));
      assert.deepEqual(seen.said, seen.expected.map(text => [text, true, true]), 'a late failure stays as long as a rejected request');
      assert.deepEqual(seen.labels, seen.expected.map(text => [`二: ${text}`, text]));
    }
  });
});

test('the same retry rule covers stage, queue and both Remotes', {timeout: 120000}, async t => {
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote);
    const shown = (status, content) => page.evaluate(item => {
      const now = Date.now, start = now();
      state.retryActivityById = {};
      shouldShowRetryButton(item);
      Date.now = () => start + 60_000;
      try { return shouldShowRetryButton(item); } finally { Date.now = now; clearTimeout(state.retryButtonTimer); state.retryButtonTimer = null; }
    }, song('x', status, content));
    for (const code of ['content_paid', 'content_series']) for (const status of ['failed', 'downloading', 'pending', 'ready'])
      assert.equal(await shown(status, {code}), false, `${code} ${status}`);
    assert.deepEqual([await shown('downloading', {}), await shown('downloading', {code: 'content_no_media'}), await shown('failed', {code: 'content_no_media'}), await shown('pending', {})], [true, true, true, false]);
  });
});

test('each error keeps its own link even when the words are the same', {timeout: 120000}, async t => {
  const other = 'https://www.bilibili.com/video/BV1yy411c7mD';
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote);
    await page.route('**/api/playlist/add', route => {
      const vip = route.request().postDataJSON().url === 'vip';
      return route.fulfill({status: 400, json: {ok: false, code: vip ? 'content_vip' : 'content_paid', error: 'x', official_url: vip ? other : VIDEO}});
    });
    const seen = await page.evaluate(async () => {
      const fail = url => submitAddRequest(url, 'tail', {requesterName: 'Singer'}).then(() => null, error => error);
      const [paid, vip] = await Promise.all([fail('paid'), fail('vip')]);
      const toast = document.querySelector('#app-toast'), links = [];
      const show = (message, isError = true) => { setAppMessage(message, isError); links.push(toast.querySelector('a')?.href || ''); };
      show(vip); show(paid); show(paid.message); show(paid); show(t('request.addedTail'), false);
      return {same: paid.message === vip.message, links};
    });
    assert.deepEqual(seen, {same: true, links: [other, VIDEO, '', VIDEO, '']});
  });
});

// From the actual request to the words on screen; only the reply is supplied.
const failures = [
  [{error: 'C:/private?token=FAKE', code: 'new_code'}, null, ['add', 'retry', 'audio', 'draw']],
  [{error: 'content_check_timeout'}, 'contentGate.checkTimeout', ['add', 'retry', 'audio']],
  [{error: '卡池是空的，请在「自定义卡池」中选择来源', code: 'gatcha_empty_pool'}, 'gatcha.poolEmpty', ['draw']],
  [{error: '共享曲库暂时不可用', code: 'unavailable'}, 'gatcha.catalogUnavailable', ['draw']],
  [{error: '这个范围暂时没有歌曲', code: 'empty_pool'}, 'gatcha.scopeEmpty', ['draw']],
  [{error: '当前不在自动缓存窗口中', code: 'retry_not_allowed'}, 'cache.retryNotDue', ['retry']],
  [{error: 'Trusted distribution aria2 packages unavailable', code: 'cache'}, 'error.aria2Missing', ['audio']],
  [{error: '此 Beta 点歌列表最多 200 首', code: 'queue_full'}, null, ['add']],
];
async function askFor(page, operation) {
  return page.evaluate(async operation => {
    setAppMessage(''); if (typeof setFormMessage === 'function') setFormMessage('');
    if (operation === 'add') await (typeof addByUrl === 'function' ? addByUrl('https://www.bilibili.com/video/BV1xx411c7mD') : handleAddByUrl('https://www.bilibili.com/video/BV1xx411c7mD', 'tail', null));
    if (operation === 'retry') {
      window.confirm = () => true;
      document.querySelector('#queue-list [data-id="gone"] [data-action="retry-cache"], #playlist [data-id="gone"] [data-action="retry-cache"]').click();
      if (typeof confirmRemoteAction === 'function') {
        await new Promise(resolve => requestAnimationFrame(resolve));
        document.querySelector('#duplicate-request-dialog[open] #duplicate-request-confirm').click();
      }
      for (let n = 0; n < 200 && !(document.querySelector('#remote-toast-message') || document.querySelector('#app-toast')).textContent.trim(); n += 1) await new Promise(resolve => setTimeout(resolve, 20));
    }
    if (operation === 'audio') await BilikaraPartSelector.cacheAudio({item: {id: 'now', item_incarnation_id: 'now-1', cache_status: 'ready'}, page: 2, snapshot: state.data, post: apiPost, refresh() {}, reportError: error => setAppMessage(error, true)});
    const host = typeof activateHostWorkspace === 'function';
    if (operation === 'draw') {
      state.data.bbdown = {...state.data.bbdown, logged_in: true, login: {...state.data.bbdown?.login, logged_in: true}};
      if (host) activateHostWorkspace('random');
      await handleGatchaDraw();
    }
    await new Promise(resolve => requestAnimationFrame(resolve));
    const toast = document.querySelector(host && operation === 'draw' ? '#gatcha-message' : '#app-toast'), box = toast.getBoundingClientRect();
    return {fits: box.width > 0 && box.height > 0 && box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight && toast.scrollWidth <= toast.clientWidth + 1 && toast.scrollHeight <= toast.clientHeight + 1, text: (toast.querySelector('#remote-toast-message') || toast).textContent.trim(), leaked: /FAKE|C:\/private|invalid_response|content_check|Trusted distribution aria2 packages|playlist items/.test(document.body.textContent)};
  }, operation);
}
async function assertFailures(page, label, languages = ['zh', 'en', 'ja'], answer = payload => page.evaluate(value => { window.fixtureReply = value; }, payload)) {
  for (const language of languages) {
    await appearance(page, language, 'light');
    for (const [payload, key, operations] of failures) {
      await answer(payload);
      for (const operation of operations) {
        const seen = await askFor(page, operation);
        const expected = await page.evaluate(key => t(key, {name: t('gatcha.poolConfig')}), key || (operation === 'draw' ? 'gatcha.drawFailed' : 'error.requestFailed'));
        if (payload.code === 'new_code' && ['audio', 'draw'].includes(operation)) await shot(page, `failure-${operation}-${label}-${language}`);
        if (label === 'Host' && operation === 'draw') await page.evaluate(() => activateHostWorkspace('queue'));
        assert.deepEqual([seen.text, seen.leaked, seen.fits], [expected, false, true], `${label} ${language} ${operation} ${JSON.stringify(payload)}`);
      }
    }
  }
}

test('failed requests keep specific advice on the Host and LAN Remote', {timeout: 120000}, async t => {
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote);
    await page.setViewportSize({width: remote ? 360 : 700, height: 740});
    if (!remote) await page.evaluate(() => activateHostWorkspace('queue'));
    let reply;
    for (const path of ['playlist/add', 'cache/retry', 'cache/audio', 'gatcha/candidate*']) await page.route('**/api/' + path, route => route.fulfill({status: 400, json: {ok: false, ...reply}}));
    await page.evaluate(([current, playlist]) => inject(current, playlist), [song('now', 'ready', {}, '已缓存'), [song('gone', 'failed', {}, 'P2 [durl_missing]')]]);
    await assertFailures(page, remote ? 'Remote' : 'Host', undefined, payload => { reply = payload; });
    // Business branches still see the original reply.
    reply = {code: 'duplicate_session_request', error: '本次已经点过', session_entry: {request_count: 2, display_title: '旧歌'}};
    const asked = page.evaluate(remote => { setAppMessage(''); return remote ? addByUrl('BV1xx411c7mD') : handleAddByUrl('BV1xx411c7mD', 'tail', null); }, remote);
    await page.waitForFunction(() => /旧歌/.test([...document.querySelectorAll('dialog[open], #confirm-modal, #confirm-popover, [role="dialog"], [role="alertdialog"]')].map(node => node.textContent).join('')));
    if (remote) await page.evaluate(() => elements.duplicateDialog.close(''));
    await asked;
  });
});

test('one finished download leaves every other row and its focused link alone', {timeout: 120000}, async t => {
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote);
    if (!remote) await page.evaluate(() => activateHostWorkspace('queue'));
    const list = remote ? '#queue-list' : '#playlist', paid = song('paid', 'failed', {code: 'content_paid', official_url: VIDEO});
    const put = (...others) => page.evaluate(([current, playlist]) => inject(current, playlist), [song('now', 'ready', {}, '已缓存'), [paid, ...others]]);
    await put(song('next', 'downloading', {}, '缓存中 20%'), song('gone', 'failed', {}, 'video_unavailable'), song('silent', 'failed', {}, ''));
    assert.match(await page.evaluate(([list, note]) => document.querySelector(`${list} [data-id="silent"] ${note}`).textContent, [list, remote ? '.queue-note' : '.song-note']), words.zh.report);
    await page.evaluate(list => {
      window.fixtureRows = [...document.querySelectorAll(`${list} [data-id="paid"], ${list} [data-id="next"], ${list} [data-id="gone"]`)].filter(node => node.matches('.queue-item, .song-item'));
      window.fixtureLink = fixtureRows[0].querySelector('.content-notice-link');
      fixtureLink.focus();
    }, list);
    await put(song('next', 'ready', {}, '已缓存'), song('gone', 'ready', {}, '已缓存'), song('silent', 'ready', {}, ''));
    assert.equal(await page.evaluate(([list, note]) => document.querySelector(`${list} [data-id="silent"] ${note}`).textContent, [list, remote ? '.queue-note' : '.song-note']), '', 'a finished song drops the advice');
    await settle(page);
    const seen = await page.evaluate(remote => ({
      connected: fixtureRows.map(node => node.isConnected), focused: document.activeElement === fixtureLink,
      states: fixtureRows.slice(1).map(node => [node.querySelector(remote ? '.queue-state' : '.song-size-label').textContent, node.querySelector(remote ? '.queue-note' : '.song-note').textContent, node.querySelector('[data-action="retry-cache"]').getClientRects().length]),
      ready: remote ? fixtureRows.map(node => node.classList.contains('ready')) : null, waiting: t('status.failed'),
    }), remote);
    assert.deepEqual([seen.connected, seen.focused], [[true, true, true], true]);
    for (const [label, note, retry] of seen.states) assert.deepEqual([label === seen.waiting, note, retry], [false, '', 0], 'the finished rows did change');
    if (remote) assert.deepEqual(seen.ready, [false, true, true]);
  });
});

// The older iOS App's Remote cannot open a page, so it only explains. The current one marks itself and can.
{
  const webkit = system => `Mozilla/5.0 (${system}) AppleWebKit/605.1.15 (KHTML, like Gecko)`;
  const iphone = webkit('iPhone; CPU iPhone OS 17_5 like Mac OS X'), mark = ' bilikaraRemoteMode/1';
  for (const [name, remote, userAgent, width, links] of [
    ['the in-app Remote of an older iPhone App shows no link that would do nothing', true, iphone + ' Mobile/15E148', 390, 0],
    ['the in-app Remote on an iPhone shows official links', true, iphone + mark, 390, 1],
    ['the in-app Remote on an iPad shows official links', true, webkit('iPad; CPU OS 17_5 like Mac OS X') + mark, 820, 1],
    ['the in-app Remote on an iPad asking for desktop pages shows official links', true, webkit('Macintosh; Intel Mac OS X 10_15_7') + mark, 820, 1],
    ['the iOS Host shows official links', false, iphone + ' Mobile/15E148', 390, 1],
  ]) test(name, {timeout: 120000}, async t => {
    const {page} = await open(t, remote, {userAgent, viewport: {width, height: 800}});
    await page.route('**/api/playlist/add', route => route.fulfill({status: 400, json: {ok: false, code: 'content_paid', error: 'content_paid', official_url: VIDEO}}));
    await page.evaluate(([current, playlist]) => inject(current, playlist), [song('now', 'failed', {code: 'content_vip', official_url: VIDEO}), [song('paid', 'failed', {code: 'content_paid', official_url: VIDEO})]]);
    const seen = await page.evaluate(async remote => {
      const error = await submitAddRequest('x', 'tail', {requesterName: 'Singer'}).catch(error => error);
      setAppMessage(error, true);
      const spots = [document.querySelector(remote ? '#queue-list .queue-note' : '#playlist .song-note'), document.querySelector(remote ? '#current-cache-state' : '#queue-current-cache-detail'), document.querySelector('#app-toast')];
      return {text: spots.map(node => node.textContent), links: spots.map(node => [...node.querySelectorAll('a')].map(link => link.href))};
    }, remote);
    for (const text of seen.text) assert.match(text, words.zh.paid);
    assert.deepEqual(seen.links, Array(3).fill(links ? [VIDEO] : []));
  });
}

// The Host has confirmed a restriction, but its cache job still says pending.
test('a restricted current song and the stage lists read as unplayable before the cache job stops', {timeout: 120000}, async t => {
  const blocked = song('now', 'pending', {code: 'content_series', official_url: SERIES}, '等待缓存');
  const next = [song('series', 'pending', {code: 'content_series', official_url: SERIES}, '等待缓存'), song('later', 'pending', {}, 'video_check_deferred'), song('playable', 'ready', {code: 'content_vip'}, '已缓存')];
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote);
    if (!remote) await page.evaluate(() => activateHostWorkspace('queue'));
    for (const language of ['zh', 'en', 'ja']) {
      await appearance(page, language, 'light');
      await page.evaluate(([current, playlist]) => inject(current, playlist), [blocked, next]);
      await settle(page);
      if (remote) {
        const seen = await page.evaluate(() => { const node = document.querySelector('#current-cache-state');
          return {failed: node.classList.contains('failed'), text: node.textContent, waiting: t('status.waiting')}; });
        assert.ok(seen.failed && !seen.text.includes(seen.waiting), JSON.stringify(seen));
        continue;
      }
      const seen = await page.evaluate(([current, playlist]) => {
        const label = t('contentGate.state'), row = document.querySelector('#queue-current');
        renderPreparingHostPlaybackState(state.data.current_item);
        const stage = [...elements.playerFrame.querySelectorAll('.empty-state p')].filter(node => !node.hidden).map(node => node.textContent);
        const overlay = BilikaraPresentationRenderer.ensureOverlay(document.body.appendChild(document.createElement('div')));
        BilikaraPresentationRenderer.renderOverlay(overlay, presentationHostAnnouncementSnapshot());
        const badges = [...overlay.querySelectorAll('.queue-order[data-cache-state]')].map(node => node.dataset.cacheState).filter(Boolean);
        overlay.parentElement.remove();
        const scene = currentPresentationScene().displayMetadata;
        state.data = {...state.data, current_item: {...current, cache_status: 'ready', cache_message: '已缓存'}};
        const ready = [currentStatusForItem(state.data.current_item).state, currentPresentationScene().displayMetadata.cacheStatus];
        state.data = {...state.data, current_item: current};
        return {label, state: row.dataset.state, tag: elements.queueCurrentTag.textContent, badge: elements.queueCurrentProgressBadge.classList.contains('failed'), stage, badges,
          scene: [scene.cacheStatus, scene.cacheDetail], reason: t('contentGate.series'), ready};
      }, [blocked, next]);
      assert.deepEqual([seen.state, seen.tag, seen.badge], ['failed', seen.label, true], language);
      assert.deepEqual(seen.stage, [seen.label, seen.reason], language);
      assert.deepEqual(seen.badges, ['failed', 'pending', 'ready'], language);
      assert.deepEqual(seen.scene, ['failed', seen.reason], language);
      assert.deepEqual(seen.ready, ['playing', 'ready'], 'a song already cached keeps playing');
    }
  });
});

for (const remote of [false, true]) test(`gacha notices and a retried song on phones, ${remote ? 'Remote' : 'Host'}`, {timeout: 120000}, async t => {
  const {page} = await open(t, remote, {viewport: {width: 390, height: 800}, isMobile: true, hasTouch: true});
  let candidate = {ok: true, data: {bvid: 'BV1xx411c7mD', title: '幸运歌曲', url: VIDEO, skipped_content_code: 'content_vip'}};
  await page.route('**/api/gatcha/candidate*', route => route.fulfill({status: candidate.ok ? 200 : 400, json: candidate}));
  await page.evaluate(() => { state.data.bbdown = {...state.data.bbdown, logged_in: true, login: {...state.data.bbdown?.login, logged_in: true}}; });
  const message = async () => {
    await page.evaluate(() => handleGatchaDraw());
    return page.evaluate(remote => document.querySelector(remote ? '#remote-toast-message' : '#gatcha-message').textContent, remote);
  };
  assert.match(await message(), words.zh.skipped);
  candidate = {ok: false, code: 'content_series', error: 'content_series', official_url: SERIES};
  assert.match(await message(), /番剧或影视内容.*再抽一次/);

  if (!remote) await page.evaluate(() => { document.querySelector('[data-android-page="queue"]')?.click(); activateHostWorkspace('queue'); });
  await page.evaluate(playlist => inject(null, playlist), queue);
  await settle(page);
  const list = remote ? '#queue-list' : '#playlist';
  // A row's link keeps focus while its song's other details repaint.
  assert.equal(await page.evaluate(([list, playlist]) => {
    const link = document.querySelector(list + ' [data-id="paid"] .content-notice-link');
    link.focus();
    inject(null, playlist.map(item => item.id === 'again' ? {...item, cache_progress: .4, cache_message: '缓存中 40%'} : item));
    return document.activeElement === link;
  }, [list, queue]), true);
  // Retrying an uncertain failure shows progress at once.
  const retried = queue.map(item => item.id === 'nomedia' ? {...item, cache_status: 'pending', cache_message: '等待缓存'} : item);
  assert.doesNotMatch(await page.evaluate(([list, playlist]) => {
    inject(null, playlist);
    return document.querySelector(list + ' [data-id="nomedia"]').textContent;
  }, [list, retried]), /没有提供可播放/);
});

// In a row of the queue the link takes 44px of its own by touch: nothing of it
// reaches a button, its touch target or another song.
for (const engine of [chromium, webkit]) for (const touch of [true, false]) for (const remote of [false, true]) test(`${engine.name()} the official link of a queued song and the buttons beside it by ${touch ? 'touch' : 'mouse'}, ${remote ? 'Remote' : 'Host'}`, {timeout: 120000}, async t => {
  const {page, popups} = await open(t, remote, {engine, viewport: {width: 390, height: 800}, isMobile: touch, hasTouch: touch});
  const list = remote ? '#queue-list' : '#playlist', RETRY = '[data-action="retry-cache"]', MENU = '.menu-toggle';
  await page.route('**/api/cache/retry', route => route.fulfill({json: {ok: true, data: {}}}));
  // Presses only: a mouse would also start to select the text beside a button.
  await page.addStyleTag({content: '* { user-select: none !important; -webkit-user-select: none !important; }'});
  await page.evaluate(() => {
    window.reached = [];
    window.addEventListener('click', event => {
      window.reached.push(event.target.closest('a, button'));
      if (window.recordOnly) { event.preventDefault(); event.stopImmediatePropagation(); }
    }, true);
  });
  // Rendered anew; the next test turns the phone and changes the width of a list that stays.
  const fresh = async () => {
    await page.evaluate(playlist => { document.querySelector('#app-toast').classList.add('hidden'); window.reached = []; inject(null, []); inject(null, playlist); }, queue);
    await settle(page);
  };
  for (const width of [320, 360, 390, 700, 1280]) {
    await page.setViewportSize({width, height: 800});
    if (!remote) await page.evaluate(() => { document.querySelector('[data-android-page="queue"]')?.click(); activateHostWorkspace('queue'); });
    for (const language of ['zh', 'en', 'ja']) {
      await appearance(page, language, 'light');
      await fresh();
      const label = `${width} ${language}`;
      const seen = await page.evaluate(([list, touch]) => [...document.querySelectorAll(list + ' .content-notice-link')].map(link => {
        const row = link.closest('[data-id]');
        row.scrollIntoView({block: 'center'});
        const at = (x, y) => document.elementFromPoint(x, y)?.closest('a, button'), box = link.getBoundingClientRect(), bounds = row.getBoundingClientRect(), middle = box.left + box.width / 2;
        const hits = Array.from({length: 120}, (_, i) => Math.floor(box.top) - 38 + i).filter(y => at(middle, y + .5) === link);
        const buttons = [row.previousElementSibling, row, row.nextElementSibling].filter(Boolean).flatMap(near => [...near.querySelectorAll('button')]).filter(node => node.getClientRects().length).map(node => {
          const own = node.getBoundingClientRect(), rows = Array.from({length: Math.floor(own.height)}, (_, i) => own.top + i + .5).filter(y => y > 0 && y < innerHeight);
          const across = touch ? Math.max(44, own.width) : own.width, down = touch ? Math.max(44, own.height) : own.height, x = own.left + own.width / 2, y = own.top + own.height / 2;
          // The middle is the button's from edge to edge, no point of its box or touch
          // target is the link's, and by touch 6px stay between their boxes.
          return {name: node.className, whole: rows.every(y => at(x, y) === node),
            apart: (x + across / 2 <= box.left || x - across / 2 >= box.right || y + down / 2 <= box.top || y - down / 2 >= box.bottom)
              && (!touch || own.right + 6 <= box.left || own.left - 6 >= box.right || own.bottom + 6 <= box.top || own.top - 6 >= box.bottom),
            free: !row.contains(node) || rows.every(y => Array.from({length: Math.ceil(own.width / 2)}, (_, i) => own.left + 1 + i * 2).every(x => at(x, y) !== link))};
        });
        return {id: row.dataset.id, height: box.height, hits: hits.length, joined: hits.at(-1) - hits[0] + 1 === hits.length,
          inside: box.top >= bounds.top && box.bottom <= bounds.bottom && hits[0] + 1 > bounds.top && hits.at(-1) < bounds.bottom,
          text: link.scrollWidth <= Math.ceil(box.width), spills: row.scrollHeight - row.clientHeight, menu: row.querySelector('.menu-toggle')?.getClientRects().length > 0,
          taken: buttons.filter(button => !button.whole || !button.apart || !button.free)};
      }), [list, touch]);
      assert.ok(seen.length >= 5, label);
      assert.deepEqual(seen.filter(link => link.hits < (touch ? 44 : 14) || (touch && link.height < 44) || !link.joined || !link.inside || !link.text || link.spills > 1 || !link.menu || link.taken.length), [], label);
      // With the link in the middle of the page, a press on the lowest pixel of a
      // button is the button's. One width lets it act, and presses 5px above the
      // edge too; elsewhere it is only recorded, so the list need not be made anew.
      const acts = width === 390;
      for (const [id, button] of [['short', RETRY], ['short', MENU], ['paid', MENU]]) for (const above of acts ? [1.5, 5] : [1.5]) {
        if (acts) await fresh();
        const [x, y] = await page.evaluate(([row, button, above, acts]) => {
          window.reached = [];
          window.recordOnly = !acts;
          document.querySelector(row + ' .content-notice-link').scrollIntoView({block: 'center'});
          const box = [...document.querySelectorAll(`${row} ${button}`)].find(node => node.getClientRects().length).getBoundingClientRect();
          return [box.left + box.width / 2, Math.ceil(box.bottom) - above];
        }, [`${list} [data-id="${id}"]`, button, above, acts]);
        await (touch ? page.touchscreen.tap(x, y) : page.mouse.click(x, y));
        await page.waitForFunction(() => window.reached.length > 0);
        assert.deepEqual(await page.evaluate(button => window.reached.map(node => Boolean(node?.matches(button))), button), [true], `${label} ${id} ${button} ${above}px`);
        if (remote && acts && button === RETRY) {
          const dialog = page.locator('#duplicate-request-dialog');
          await dialog.waitFor({state: 'visible'});
          await page.keyboard.press('Escape');
          await dialog.waitFor({state: 'hidden'});
        }
      }
      if (acts) await page.keyboard.press('Escape');
    }
  }
  // The link itself still opens the page, at its upper edge too.
  await page.setViewportSize({width: 390, height: 800});
  await appearance(page, 'zh', 'light');
  await fresh();
  assert.deepEqual(popups, [], 'no press on a button opened a page');
  const [x, y] = await page.evaluate(list => {
    window.recordOnly = true;
    const link = document.querySelector(list + ' [data-id="paid"] .content-notice-link');
    link.scrollIntoView({block: 'center'});
    const box = link.getBoundingClientRect();
    return [box.left + box.width / 2, Math.ceil(box.top) + .5];
  }, list);
  await (touch ? page.touchscreen.tap(x, y) : page.mouse.click(x, y));
  await page.waitForFunction(() => window.reached.at(-1)?.matches('.content-notice-link'));
});

// Turning the phone or changing the window wraps the text of rows that stay as they
// are. WebKit then kept their old height, and a press on the next song opened the page.
for (const engine of [chromium, webkit]) for (const remote of [false, true]) test(`${engine.name()} an official link stays in its own row when the width changes, ${remote ? 'Remote' : 'Host'}`, {timeout: 120000}, async t => {
  const {page, popups} = await open(t, remote, {engine, viewport: {width: 390, height: 800}, isMobile: true, hasTouch: true});
  const list = remote ? '#queue-list' : '#playlist';
  const size = async (width, height) => {
    await page.setViewportSize({width, height});
    if (!remote) await page.evaluate(() => { document.querySelector('[data-android-page="queue"]')?.click(); activateHostWorkspace('queue'); });
    await settle(page);
  };
  const fresh = async () => { await page.evaluate(playlist => { inject(null, []); inject(null, playlist); }, queue); await settle(page); };
  const read = () => page.evaluate(list => [...document.querySelectorAll(list + ' > [data-id]')].map(row => {
    const bounds = row.getBoundingClientRect(), link = row.querySelector('.content-notice-link')?.getBoundingClientRect();
    return {id: row.dataset.id, height: bounds.height, linked: Boolean(link), over: link ? Math.max(link.bottom - bounds.bottom, bounds.top - link.top) : 0};
  }), list);
  await page.evaluate(() => {
    window.reached = [];
    window.addEventListener('click', event => { window.reached.push([event.target.closest('[data-id]')?.dataset.id, Boolean(event.target.closest('a'))]); }, true);
  });
  for (const language of ['zh', 'en', 'ja']) {
    await appearance(page, language, 'light');
    const made = {};
    for (const [width, height] of [[320, 800], [390, 800]]) { await size(width, height); await fresh(); made[width] = await read(); }
    for (const [from, to] of [[[390, 800], [320, 800]], [[320, 800], [390, 800]], [[844, 390], [390, 844]]]) {
      const label = `${language} ${from}>${to}`;
      await size(...from); await fresh();
      await page.evaluate(list => { window.kept = [...document.querySelectorAll(list + ' > [data-id]')]; }, list);
      await size(...to);
      assert.equal(await page.evaluate(() => kept.every(row => row.isConnected)), true, 'the rows were not made anew');
      const rows = await read();
      for (const [index, row] of rows.entries()) if (row.linked) {
        assert.ok(row.over <= -1, `${label} ${JSON.stringify(row)}`);
        assert.ok(Math.abs(row.height - made[to[0]][index].height) <= .5, `${label} as if made at this width: ${JSON.stringify([row, made[to[0]][index]])}`);
      }
      // A press at the top of the next song belongs to that song. Both engines move a
      // press on empty room up to 12px from a link to it, in every list. The next song's
      // own content starts at 14px.
      for (const [index, row] of rows.entries()) {
        const next = rows[index + 1];
        if (!row.linked || !next) continue;
        for (const down of [to[0] === 320 ? 12 : 14, 20]) {
          const [x, y] = await page.evaluate(([list, id, down]) => {
            window.reached = [];
            const row = document.querySelector(`${list} > [data-id="${id}"]`), link = row.querySelector('.content-notice-link');
            link.scrollIntoView({block: 'center'});
            const box = link.getBoundingClientRect();
            return [box.left + box.width / 2, row.nextElementSibling.getBoundingClientRect().top + down];
          }, [list, row.id, down]);
          await page.touchscreen.tap(x, y);
          await page.waitForFunction(() => window.reached.length > 0);
          assert.deepEqual(await page.evaluate(() => window.reached), [[next.id, false]], `${label} ${down}px into ${next.id}`);
        }
      }
    }
  }
  assert.deepEqual(popups, [], 'no press opened a page');
});

// The end of a long list, where every row that kept an old height adds up: it must
// not reach the panel below or lie under the dock, and its controls must work.
for (const engine of [chromium, webkit]) for (const count of [5, 13, 80]) test(`${engine.name()} a Remote queue of ${count} songs ends where its last song ends when the width changes`, {timeout: 120000}, async t => {
  const {page, popups} = await open(t, true, {engine, viewport: {width: 390, height: 800}, isMobile: true, hasTouch: true});
  const rows = count => Array.from({length: count}, (_, i) => { const item = queue[[0, 7, 4, 9, 3][i % 5]]; return {...item, id: `n${i}`, item_incarnation_id: `n${i}-1`}; });
  const size = async (width, height) => { await page.setViewportSize({width, height}); await settle(page); };
  const fresh = async count => { await page.evaluate(playlist => { inject(null, []); inject(null, playlist); }, rows(count)); await settle(page); };
  const read = () => page.evaluate(() => {
    const bottom = node => node.getBoundingClientRect().bottom + scrollY, list = document.querySelector('#queue-list'), panel = document.querySelector('.queue-panel');
    return {heights: [...list.children].map(row => row.offsetHeight), list: list.offsetHeight, panel: panel.offsetHeight,
      last: bottom(panel) - bottom(list.lastElementChild), below: document.querySelector('.gatcha-panel').getBoundingClientRect().top + scrollY - bottom(panel)};
  });
  await page.evaluate(() => { window.reached = []; window.addEventListener('click', event => {
    window.reached.push(event.target.closest('a, button')); if (event.target.closest('a')) { event.preventDefault(); event.stopImmediatePropagation(); } }, true); });
  for (const language of ['zh', 'en', 'ja']) {
    await appearance(page, language, 'light');
    const turns = [[[390, 800], [320, 800]], [[320, 800], [390, 800]], [[844, 390], [390, 844]], [[390, 844], [844, 390]]], made = new Map();
    for (const [from, to] of turns) for (const at of count === 5 ? ['end'] : ['start', 'middle', 'end']) {
      const label = `${count} ${language} ${from}>${to} ${at}`;
      if (at === 'start' || count === 5) { await size(...to); await fresh(count); made.set(String(to), await read()); }
      await size(...from); if (at === 'start' || count === 5) await fresh(count);
      const kept = await page.evaluate(at => {
        const rows = [...document.querySelectorAll('#queue-list > *')], row = rows[{start: 0, middle: rows.length >> 1, end: rows.length - 1}[at]];
        row.scrollIntoView({block: 'center'}); window.keptRow = row; window.keptLink = row.querySelector('.content-notice-link'); keptLink?.focus({preventScroll: true});
        return Boolean(keptLink);
      }, at);
      await size(...to);
      assert.deepEqual(await read(), made.get(String(to)), `${label}: as if made at this width`);
      assert.ok(await page.evaluate(kept => keptRow.isConnected && (!kept || document.activeElement === keptLink), kept), `${label}: the rows and the focus stay`);
      if (at !== 'end') continue;
      for (const wanted of ['.content-notice-link', '[data-drag-handle]']) {
        const point = await page.evaluate(wanted => {
          window.reached = [];
          const node = document.querySelector('#queue-list > :last-child ' + wanted);
          node.scrollIntoView({block: 'center'});
          const box = node.getBoundingClientRect(), x = box.left + box.width / 2, y = box.top + box.height / 2;
          return {x, y, free: node.contains(document.elementFromPoint(x, y))};
        }, wanted);
        assert.ok(point.free, `${label} ${wanted}`);
        await page.touchscreen.tap(point.x, point.y);
        await page.waitForFunction(() => window.reached.length > 0);
        assert.equal(await page.evaluate(wanted => reached[0] === document.querySelector('#queue-list > :last-child ' + wanted), wanted), true, `${label} ${wanted}`);
      }
    }
  }
  assert.deepEqual(popups, []);
});

// The history stands in the same place and grew past the panel below as well.
for (const engine of [chromium, webkit]) test(`${engine.name()} the Remote history ends above the next panel when the width changes`, {timeout: 120000}, async t => {
  const {page} = await open(t, true, {engine, viewport: {width: 390, height: 800}, isMobile: true, hasTouch: true});
  const size = async (width, height) => { await page.setViewportSize({width, height}); await settle(page); };
  await page.locator('#history-view-button').click();
  for (const language of ['zh', 'en', 'ja']) {
    await appearance(page, language, 'light');
    await page.evaluate(() => renderHistory(Array.from({length: 30}, (_, i) => ({display_title: `历史歌曲 ${i + 1}`, title: `历史歌曲 ${i + 1}`, requested_at: 1700000000 + i,
      request_count: 1, requester_name: 'Singer', original_url: `https://www.bilibili.com/video/BV17x411w7KC?p=${i + 1}`}))));
    for (const [from, to] of [[[390, 800], [320, 800]], [[430, 932], [360, 800]], [[320, 800], [390, 800]], [[844, 390], [390, 844]]]) {
      await size(...from); await size(...to);
      const seen = await page.evaluate(() => { const top = document.querySelector('.gatcha-panel').getBoundingClientRect().top, panel = document.querySelector('.queue-panel').getBoundingClientRect(), last = document.querySelector('#history-list > :last-child').getBoundingClientRect();
        return {gap: top - panel.bottom, inside: panel.bottom - last.bottom}; });
      assert.ok(Math.abs(seen.gap - 14) <= .5 && seen.inside >= 0 && seen.inside <= 40, `history ${language} ${from}>${to} ${JSON.stringify(seen)}`);
    }
  }
});

test('a failed draw keeps the original title and explains its cause in every language', {timeout: 120000}, async t => {
  const SECRET = 'C:/private?token=FAKE', json = body => route => route.fulfill({status: 400, json: {ok: false, ...body}});
  const replies = [
    ['gatcha.drawFailed', json({error: SECRET, code: 'new_code'})], ['gatcha.drawFailed', json({error: SECRET})],
    ['gatcha.catalogUnavailable', json({error: '共享曲库暂时不可用', code: 'unavailable'})], ['contentGate.checkStart', json({error: SECRET, code: 'content_check'})],
    ['gatcha.drawFailed', route => route.abort('connectionrefused')], ['gatcha.drawFailed', route => route.fulfill({status: 502, contentType: 'text/html', body: '<html>FAKE'})],
  ];
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote, {viewport: {width: remote ? 360 : 1280, height: 740}});
    let reply;
    await page.route('**/api/gatcha/candidate*', route => reply(route));
    for (const language of ['zh', 'en', 'ja']) {
      await appearance(page, language, 'light');
      for (const [index, [key, answer]] of replies.entries()) {
        reply = answer;
        const seen = await askFor(page, 'draw'), label = `${language} ${key} ${index}`, expected = await page.evaluate(key => t(key), key);
        assert.ok(expected.trim(), label);
        assert.deepEqual([seen.text, seen.leaked, seen.fits], [expected, false, true], label);
        if (remote) continue;
        const [title, text] = await page.evaluate(() => [document.querySelector('#gatcha-error-view .gatcha-desc').innerText.trim(), document.querySelector('#gatcha-error-view').parentElement.innerText]);
        assert.equal(title, await page.evaluate(() => t('gatcha.drawFailed')), `${label}: ${title}`);
        assert.equal(text.split(expected).length, title === expected ? 3 : 2, `${label} says it once: ${text}`);
        if (index === 0) await shot(page, `draw-failed-host-${language}`);
      }
    }
  });
});

// A long message stays for eight seconds, so what lies under it must keep working.
const showMessage = (page, linked = false) => page.evaluate(async url => {
  const toast = document.querySelector('#app-toast');
  toast.classList.add('hidden');
  const hits = node => {
    const box = node.getBoundingClientRect(), x = box.left + box.width / 2, y = box.top + box.height / 2;
    return x > 0 && y > 0 && x < innerWidth && y < innerHeight && node.contains(document.elementFromPoint(x, y));
  };
  const usable = [...document.querySelectorAll('button, a[href], input, select, summary')].filter(node => !toast.contains(node) && !node.disabled && node.getClientRects().length && hits(node));
  setAppMessage({contentNotice: {message: t('contentGate.paid'), isError: true, url}});
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const box = toast.getBoundingClientRect(), dock = document.querySelector('#playback-dock:not(.hidden)')?.getBoundingClientRect(), link = toast.querySelector('a');
  const inside = node => { const {left, top, width, height} = node.getBoundingClientRect(); return left + width / 2 > box.left && left + width / 2 < box.right && top + height / 2 > box.top && top + height / 2 < box.bottom; };
  return {x: box.left + 14, y: box.top + box.height / 2, top: box.top, bottom: innerHeight - box.bottom, gap: dock && dock.top - box.bottom, onScreen: box.top >= 0 && box.left >= 0 && box.right <= innerWidth,
    usable: usable.map(node => node.id), blocked: usable.filter(node => !hits(node)).map(node => node.id || node.className), covered: usable.filter(inside).map(node => node.id), link: !link || hits(link)};
}, linked ? VIDEO : '');
const messageGone = page => page.waitForFunction(() => document.querySelector('#app-toast').classList.contains('hidden'), null, {timeout: 2000});
const messageShown = page => page.evaluate(() => !document.querySelector('#app-toast').classList.contains('hidden'));
// Counts what reaches an ordinary page button right under the message's edge.
const underneath = (page, {x, y}) => page.evaluate(([x, y]) => {
  document.querySelector('#fixture-under')?.remove();
  const button = Object.assign(document.createElement('button'), {id: 'fixture-under', style: `position:fixed;left:${x - 12}px;top:${y - 12}px;width:24px;height:24px;z-index:${getComputedStyle(document.querySelector('#app-toast')).zIndex - 1}`});
  window.reached = 0;
  button.addEventListener('click', () => { window.reached += 1; });
  document.querySelector('#app-toast').before(button);
}, [x, y]);

test('a plain message takes no tap anywhere; one with a link takes its own and closes', {timeout: 180000}, async t => {
  const songs = [song('now', 'ready', {}, '已缓存'), Array.from({length: 12}, (_, index) => song('s' + index, 'ready', {}, '已缓存'))];
  for (const remote of [false, true]) await t.test(remote ? 'Remote' : 'Host', async t => {
    const {page} = await open(t, remote, {hasTouch: true});
    await page.evaluate(([current, playlist]) => inject(current, playlist), songs);
    const covered = new Set();
    for (const [width, height, bottom] of [[360, 740, 0], [375, 812, 34], [740, 360, 0], [1280, 800, 0]]) {
      await page.setViewportSize({width, height});
      await page.evaluate(bottom => document.documentElement.style.setProperty('--fixture-safe-bottom', bottom + 'px'), bottom);
      for (const language of ['zh', 'en', 'ja']) for (const linked of [false, true]) {
        await appearance(page, language, 'light');
        await settle(page);
        const label = `${width} ${language} ${linked}`, seen = await showMessage(page, linked);
        assert.ok(seen.onScreen && seen.link, `${label} ${JSON.stringify(seen)}`);
        if (!linked) assert.deepEqual(seen.blocked, [], label);
        for (const id of seen.covered) covered.add(id);
        if (remote) assert.ok(seen.usable.includes('playback-dock') && seen.gap >= 8 && seen.gap <= 16, `${label} stays just above the playback bar: ${seen.gap}`);
      }
      if (remote) await shot(page, `message-dock-${width}`);
      // A control under it works at the first tap or click, and the text stays for its time.
      const seen = await showMessage(page);
      await underneath(page, seen);
      await page.touchscreen.tap(seen.x, seen.y);
      await page.mouse.click(seen.x, seen.y);
      assert.deepEqual([await page.evaluate(() => window.reached), await messageShown(page)], [2, true], `${width} the control under the message`);
      // A linked one closes at a tap on itself, which goes no further. Beside it the page works.
      const linked = await showMessage(page, true);
      await underneath(page, linked);
      await page.touchscreen.tap(linked.x, linked.y);
      await messageGone(page);
      assert.equal(await page.evaluate(() => window.reached), 0, `${width} only the message was tapped`);
      const beside = await showMessage(page, true), above = {x: beside.x + 40, y: beside.top - 20};
      await underneath(page, above);
      await page.touchscreen.tap(above.x, above.y);
      assert.deepEqual([await page.evaluate(() => window.reached), await messageShown(page)], [1, true], `${width} beside the message`);
      await page.evaluate(() => { document.querySelector('#fixture-under').remove(); document.querySelector('#app-toast').classList.add('hidden'); });
      if (!remote) continue;
      await showMessage(page);
      await page.locator('#playback-dock').click();
      await page.waitForFunction(() => state.playbackSheetOpen && document.querySelector('#playback-sheet-panel').getAnimations().length === 0);
      const sheet = await showMessage(page), transport = await page.evaluate(() => {
        const toast = document.querySelector('#app-toast').getBoundingClientRect();
        return [...document.querySelectorAll('#player-control-panel button[data-control-action]')].map(node => node.getBoundingClientRect()).filter(box => box.width).map(box => (box.bottom <= toast.top || box.top >= toast.bottom || box.right <= toast.left || box.left >= toast.right));
      });
      assert.deepEqual([sheet.blocked, transport], [[], [true, true, true, true]], `${width} playback sheet`);
      await shot(page, `message-sheet-${width}`);
      await page.evaluate(() => closePlaybackSheet({animate: false}));
      await page.waitForFunction(() => document.querySelector('#playback-sheet').classList.contains('hidden'));
      await page.evaluate(() => {
        // Empty export ranges disable the action before any hit testing.
        state.data.history = [{display_title: 'Song', requested_at: 1700000000}];
        state.data.session_played = [{display_title: 'Song', played_at: 1700000001}];
        openHistoryExportDialog();
      });
      const dialog = await showMessage(page);
      assert.deepEqual(dialog.blocked, [], `${width} export dialog`);
      await page.evaluate(() => { window.exported = 0; document.querySelector('#history-export-csv-button').addEventListener('click', event => { event.stopImmediatePropagation(); window.exported += 1; }, {capture: true, once: true}); });
      await page.locator('#history-export-csv-button').click();
      assert.equal(await page.evaluate(() => window.exported), 1, `${width} the covered action works`);
      await page.evaluate(() => document.querySelector('#history-export-dialog').close());
    }
    if (remote) {
      await page.evaluate(() => { document.querySelector('#playback-dock').classList.add('hidden'); document.querySelector('#remote-shell').classList.remove('has-playback-dock'); });
      assert.equal(Math.round((await showMessage(page)).bottom), 22, 'without a playback bar it keeps its place');
      // The offline notice stays until the phone is connected again.
      const offline = await page.evaluate(() => { setAppMessage(t('remote.connectionOfflineToast'), true, true); const box = document.querySelector('#app-toast').getBoundingClientRect(); return [box.left + 14, box.top + box.height / 2]; });
      await page.touchscreen.tap(...offline);
      assert.equal(await page.locator('#remote-issue-reconnect').isVisible(), true);
    } else assert.ok(covered.size > 0, 'phone layouts do show the message over playback controls');
  });
});

// The real Host page and a public Remote joined over WebRTC on this machine.
// Only the snapshot's songs and one reply are supplied; signaling is local.
test('public Remote words each queue state and a rejected request', {timeout: 110000}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-content-public-'));
  const counters = {websocketConnections: 0, signals: 0, iceConfigs: 0}, sockets = new Set();
  let host, browser, service, signaling, base;
  t.after(async () => {
    try { await browser?.close(); await signaling?.close(); }
    finally {
      for (const socket of sockets) socket.destroy();
      if (service) await new Promise(resolve => service.close(resolve));
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(binary, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/catalog/upload', {informed: true});
  await host.api('/api/session-users/add', {name: 'Singer'});
  const types = {'.js': 'application/javascript', '.css': 'text/css', '.html': 'text/html; charset=utf-8', '.json': 'application/json'};
  service = http.createServer((request, response) => {
    const {pathname} = new URL(request.url, 'http://localhost');
    if (pathname === '/v1/rooms' && request.method === 'POST') {
      request.resume();
      return response.setHeader('content-type', 'application/json').end(JSON.stringify({room_id: 'R'.repeat(27), created_at: Date.now(), expires_at: Date.now() + 3600000}));
    }
    if (pathname.startsWith('/v1/rooms/')) return response.writeHead(204).end();
    const file = path.join(root, 'static', path.basename(pathname));
    if (/^\/(?:static\/)?[a-z0-9_.-]+\.(?:js|css|html|json)$/iu.test(pathname) && existsSync(file)) {
      let body = readFileSync(file);
      if (pathname.endsWith('internet-remote-host.js')) body = body.toString().replaceAll('https://rtc.kevinx96.icu', base);
      if (pathname.endsWith('internet-remote-transport.js')) {
        const direct = 'iceServers: [{ urls: ["stun:stun.cloudflare.com:3478"] }]';
        assert.ok(body.includes(direct), 'every outside ICE server is replaced');
        body = body.toString().replace(direct, 'iceServers: []');
      }
      return response.setHeader('content-type', types[path.extname(file)]).end(body);
    }
    const proxy = http.request(new URL(request.url, host.base), {method: request.method, headers: {...request.headers, host: new URL(host.base).host, origin: host.base}},
      upstream => { response.writeHead(upstream.statusCode, upstream.headers); upstream.pipe(response); });
    response.on('close', () => proxy.destroy());
    proxy.on('error', () => response.destroy());
    request.pipe(proxy);
  });
  service.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
  await new Promise(resolve => service.listen(0, '127.0.0.1', resolve));
  base = `http://127.0.0.1:${service.address().port}`;
  signaling = localSignaling(service, {counters});

  browser = await chromium.launch({executablePath: process.env.BILIKARA_BROWSER_EXECUTABLE});
  const context = await browser.newContext({viewport: {width: 1280, height: 800}, reducedMotion: 'reduce', locale: 'zh-CN'}), errors = [];
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  // Browsers name this machine `<id>.local` for each other, which not every page can look up.
  await context.addInitScript(() => {
    const plain = value => value && {...(value.toJSON?.() ?? value), ...(value.sdp && {sdp: value.sdp.replace(/[\da-f-]+\.local/g, '127.0.0.1')}),
      ...(value.candidate && {candidate: value.candidate.replace(/[\da-f-]+\.local/g, '127.0.0.1')})};
    for (const name of ['setRemoteDescription', 'addIceCandidate']) {
      const own = RTCPeerConnection.prototype[name];
      RTCPeerConnection.prototype[name] = function (value) { return own.call(this, plain(value)); };
    }
  });
  await context.route('**/*', route => new URL(route.request().url()).origin === base ? route.continue() : route.abort());
  const publicSong = (id, cache_status, cache_message, content) => ({id, item_incarnation_id: id + '-1', media_source: null, bvid: 'BV1xx411c7mD', page: 1,
    display_title: `歌曲 ${id}`, cover_url: '', owner_mid: 0, owner_name: '', requester_name: 'Singer', requester_user_id: '', cache_status, cache_message, cache_progress: 0,
    cache_activity_at: 0, cache_download_current_bytes: 0, cache_download_total_bytes: 0, cache_download_tracks: [], selected_pages: [1], selected_durations: [], selected_parts: [],
    available_pages: [1], available_durations: [], available_parts: [], audio_variants: [], selected_audio_variant_id: '', ...(content && {content: {interactive: false, ...content}})});
  // Restriction codes travel in content alone; the two ordinary states and the
  // durl marker travel in cache_message.
  const songs = [
    publicSong('paid', 'failed', '', {code: 'content_paid', official_url: VIDEO}),
    publicSong('series', 'pending', '', {code: 'content_series', official_url: SERIES}),
    publicSong('unsafe', 'failed', '', {code: 'content_vip', official_url: 'https://evil.test/video/av1'}),
    publicSong('short', 'failed', '', {code: 'content_duration_mismatch', official_url: VIDEO}),
    publicSong('nomedia', 'failed', '', {code: 'content_no_media', official_url: VIDEO}),
    publicSong('youtube', 'failed', '', {code: 'content_youtube_restricted', official_url: 'https://www.youtube.com/watch?v=dQw4w9WgXcQ'}),
    publicSong('durl', 'failed', 'P2 [durl_missing]', {code: null, official_url: VIDEO}),
    publicSong('gone', 'failed', 'video_unavailable', {code: null, official_url: VIDEO}),
    // An unlisted cause reaches a public Remote as an empty message.
    publicSong('other', 'failed', '', {code: null, official_url: VIDEO}),
    publicSong('later', 'pending', 'video_check_deferred', {code: null, official_url: VIDEO}),
    publicSong('interactive', 'pending', '', {code: null, interactive: true, official_url: VIDEO}),
  ];
  const hostPage = await context.newPage();
  hostPage.on('pageerror', error => errors.push(error.message));
  await hostPage.route('**/api/internet-remote/state', async route => {
    const response = await route.fetch(), json = await response.json();
    // A newer revision than the join reply, so the Remote keeps these songs.
    if (json.ok) Object.assign(json.data, {playlist: songs, revision: json.data.revision + 1000,
      state_revision: (json.data.state_revision || 0) + 1000});
    await route.fulfill({response, json});
  });
  let rejection = null;
  await hostPage.route('**/api/internet-remote/dispatch', route => rejection ? route.fulfill({status: 400, json: rejection}) : route.continue());
  await hostPage.goto(base);
  await hostPage.waitForFunction(() => typeof state !== 'undefined' && Boolean(state.data));
  await hostPage.locator('#remote-mini-trigger').click();
  if (await hostPage.locator('#internet-remote-disclosure').getAttribute('aria-expanded') !== 'true') await hostPage.locator('#internet-remote-disclosure').click();
  await hostPage.locator('#internet-remote-password').fill('fixture-password');
  await hostPage.locator('#internet-remote-restart').click();
  const page = await context.newPage();
  page.on('pageerror', error => errors.push(error.message));
  await page.setViewportSize({width: 360, height: 740});
  await page.goto(`${base}/remote.html#room=${'R'.repeat(27)}&join=${'J'.repeat(43)}&expires=${Date.now() + 3600000}`);
  await page.locator('#internet-join-identity').fill('Public singer');
  await page.locator('#internet-join-password').fill('fixture-password');
  await page.locator('.internet-remote-join-card button[type="submit"]').click();
  await waitFor(() => counters.signals >= 2, 'the local offer and answer were exchanged', 20000);
  await page.waitForFunction(() => BilikaraRemoteTransport.mode === 'internet' && document.querySelectorAll('#queue-list .queue-item').length === 11
    && document.querySelector('.internet-remote-join-overlay')?.classList.contains('hidden'), null, {timeout: 20000});

  for (const [width, height] of sizes) for (const language of ['zh', 'en', 'ja']) {
    await page.setViewportSize({width, height});
    await appearance(page, language, 'light');
    await settle(page);
    const label = `public ${width} ${language}`, copy = words[language];
    const row = Object.fromEntries((await checkRows(page, '#queue-list .queue-item', true)).map(entry => [entry.id, entry]));
    assert.deepEqual(Object.keys(row), songs.map(item => item.id), label);
    assertStates(row, true, label);
    for (const entry of Object.values(row)) {
      assert.ok(entry.text && entry.fits && entry.remove, `${label} ${JSON.stringify(entry)}`);
      assert.doesNotMatch(entry.text, /content_|video_|durl_|contentGate/, label);
    }
    for (const id of ['paid', 'series', 'unsafe']) {
      assert.match(row[id].text, copy.remove, `${label} ${id}`);
      assert.equal(row[id].retry, false, `${label}: ${id} offers no retry`);
    }
    assert.match(row.paid.text, copy.paid, label);
    for (const id of ['short', 'nomedia', 'youtube', 'durl', 'gone']) assert.equal(row[id].retry, true, `${label}: ${id} can be retried`);
    assert.ok(row.other.retry && !row.other.href && copy.report.test(row.other.text), `${label} an ordinary failure keeps the cache message: ${row.other.text}`);
    assert.match(row.gone.text, copy.gone, label);
    assert.match(row.later.text, copy.later, label);
    const later = await page.evaluate(() => { const node = document.querySelector('#queue-list [data-id="later"]');
      return {failed: node.classList.contains('failed'), state: node.querySelector('.queue-state').textContent, failedWord: t('cache.failed'), status: t('status.failed')}; });
    assert.ok(!row.later.retry && !later.failed && ![later.failedWord, later.status].includes(later.state), `${label}: a postponed check is no failure ${JSON.stringify(later)}`);
    assert.match(row.interactive.text, copy.first, label);
    assert.deepEqual(['paid', 'series', 'unsafe', 'short', 'gone', 'later', 'interactive'].map(id => row[id].href), [VIDEO, SERIES, '', VIDEO, '', '', ''], `${label}: a link needs a reason and a checked address`);
    if (language === 'zh') await shot(page, `Public-queue-${width}`);
  }

  // A rejection crosses the actual relay with its reason and checked link only.
  await appearance(page, 'zh', 'light');
  for (const [official_url, href] of [[VIDEO, VIDEO], ['https://evil.test/video/av1', '']]) {
    rejection = {ok: false, code: 'content_paid', error: 'content_paid', official_url};
    await page.evaluate(() => addByUrl('https://www.bilibili.com/video/BV1xx411c7mD'));
    await page.waitForFunction(() => /付费或会员内容/.test(document.querySelector('#app-toast').textContent));
    assert.equal(await page.evaluate(() => document.querySelector('#app-toast a')?.href || ''), href);
    await page.evaluate(() => setAppMessage(''));
  }
  // The same failures cross the relay as the Host sends them, then as an older
  // Host would: with its own unfiltered text.
  await hostPage.unroute('**/api/internet-remote/dispatch');
  await hostPage.route('**/api/internet-remote/dispatch', route => {
    const {kind} = JSON.parse(route.request().postDataJSON().message);
    return rejection && ['playlist.add', 'cache.retry', 'gatcha.candidate'].includes(kind) ? route.fulfill({status: 400, json: {ok: false, ...rejection}}) : route.continue();
  });
  await page.setViewportSize({width: 360, height: 740});
  await assertFailures(page, 'public', ['zh'], payload => { rejection = payload; });
  await assertFailures(page, 'public', ['en'], payload => { rejection = payload; });
  rejection = null;
  assert.deepEqual(errors, []);
});
});
