// Rendered checks for the adopted desktop UI run-4 items on the real native Host
// (desktop) and the native alpha (Android phone Host and LAN Remote): the
// dual-screen console, the quick request form, device controls, small
// action/heading icons, the export range check and the first-page search wait.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {createRequire} from 'node:module';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const hostBinary = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY;
const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !(hostBinary && alphaBinary)
  && 'Set BILIKARA_TEST_NATIVE_HOST_BINARY and BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
let desktop, alpha;
before(async () => {
  if (skip) return;
  desktop = hostBinary || await buildNativeHost();
  alpha = alphaBinary || await buildNativeAlpha();
}, {timeout: 300000});

const CLIENTS = {
  desktop: {alpha: false},
  // The page of a Host without local videos, which keeps the library search.
  library: {alpha: true},
  phone: {alpha: true, touch: true},
  remote: {alpha: true, touch: true, remote: true},
};
const THEMES = ['light', 'dark', 'blue'];

async function open(t, kind, {width = 1440, height = 900, reducedMotion = 'no-preference', theme = 'light'} = {}) {
  const client = CLIENTS[kind];
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Run4 界面 & '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(client.alpha ? alpha : desktop, home, client.alpha
    ? [home, path.join(root, 'static')]
    : ['--headless', '--port', '0', '--data-dir', path.join(home, 'data'), '--static-dir', path.join(root, 'static')],
  isolatedEnvironment(home), client.alpha);
  for (const name of ['小夏', '北岛']) await host.api('/api/session-users/add', {name});
  browser = await chromium.launch({headless: true});
  const context = await browser.newContext({viewport: {width, height}, hasTouch: Boolean(client.touch), reducedMotion});
  if (!client.remote) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  if (kind === 'phone') await context.addInitScript(() => {
    window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter', 'exit'].includes(raw)) return;
      const {id} = JSON.parse(raw);
      queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
    }};
  });
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(host.base + (client.remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 2);
  if (client.remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: '小夏', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  } else {
    await page.evaluate(() => { fetchState = async () => false; });
    await page.waitForFunction(() => !state.statePollInFlight);
  }
  await page.evaluate(theme => { state.eventSource?.close(); setLanguage('zh'); applyTheme(theme); }, theme);
  return {page, host};
}

// Fixed session data shared by the console and export checks.
async function fixture(page) {
  await page.evaluate(() => {
    const cover = name => `${location.origin}/pic/${name}`;
    const song = (id, title, requester, pic) => ({id, item_incarnation_id: id, display_title: title,
      requester_name: requester, selected_durations: [90], cache_status: 'ready', cover_url: cover(pic)});
    state.data.current_item = song('now', '夜风列车 / 透明な街', '小夏', 'cat_2.jpg');
    state.data.playlist = [song('q1', '夏日来信 · 双语字幕版', '北岛', 'cat_1.jpg'),
      song('q2', '星屑のメロディー', '小夏', 'cat_3.jpg'), song('q3', '橘子汽水 | 城市流行曲', '北岛', 'cat_4.jpg')];
    // Newest first, as the list shows; one entry without a request time.
    state.data.history = [
      {key: 'h0', display_title: '最新', requested_at: 300, request_count: 1, requester_name: '小夏'},
      {key: 'h1', display_title: '没有时间', requested_at: 0, request_count: 1, requester_name: '小夏'},
      {key: 'h2', display_title: '中间', requested_at: 200, request_count: 2, requester_name: '小夏'},
      {key: 'h3', display_title: '最早', requested_at: 100, request_count: 1, requester_name: '小夏'},
    ];
    state.data.session_played = [
      {item_id: 'p0', display_title: '本场第二首', played_at: 20, requester_name: '北岛'},
      {item_id: 'p1', display_title: '本场第一首', played_at: 10, requester_name: '北岛'},
    ];
    if (typeof renderPresentationHostSurface === 'function') render();
  });
}

const box = node => { const r = node.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height}; };

test('export range previews follow the Rust export order and omit archived sessions', () => {
  const require = createRequire(import.meta.url);
  const api = require(path.join(root, 'static/export-download.js'));
  const data = {
    history: [
      {display_title: 'newest', requested_at: 300}, {display_title: 'missing', requested_at: 0},
      {display_title: 'tie-a', requested_at: 100}, {title: 'tie-b', requested_at: 100},
    ],
    session_played: [{display_title: 'second', played_at: 20}, {display_title: 'first', played_at: 10}],
  };
  assert.deepEqual(api.exportPreviewModel(data, 'history'), {count: 4, titles: ['tie-a', 'tie-b']},
    'chronological, equal timestamps keep snapshot order, missing timestamps last');
  assert.deepEqual(api.exportPreviewModel(data, 'played'), {count: 2, titles: ['first', 'second']});
  assert.deepEqual(api.exportPreviewModel({history: [{requested_at: 0, display_title: 'only'}]}, 'history'), {count: 1, titles: ['only']});
  assert.equal(api.exportPreviewModel(data, 'played-2026-12-01_20-00.json'), null, 'archived sessions are not in the snapshot');
  assert.equal(api.exportPreviewModel({}, 'history'), null);
});

test('export range previews label registered songs without exposing file identities', () => {
  const require = createRequire(import.meta.url);
  const {exportPreviewModel} = require(path.join(root, 'static/export-download.js'));
  const file = {media_source: {provider: 'local', device_id: 'host', file_id: 'a'.repeat(32)},
    key: 'local:host:' + 'a'.repeat(32), title: '林 - 【ニコカラ】BV1234567890', artist: '林', requested_at: 1, played_at: 1};
  const network = {media_source: {provider: 'youtube'}, display_title: ' Online ', artist: 'Ignored', requested_at: 2};
  const data = {history: [network, file], session_played: [file,
    {item_id: 'lan', key: file.key, display_title: file.title, played_at: 3}]};
  const title = file.title;
  for (const translate of [undefined, key => key, () => '']) {
    assert.deepEqual(exportPreviewModel(data, 'history', translate), {count: 2, titles: [title, 'Online']});
    assert.deepEqual(exportPreviewModel(data, 'played', translate), {count: 2, titles: [title, file.title]});
  }
  for (const label of ['本地视频', 'Local video', 'ローカル動画']) {
    const translate = key => { assert.equal(key, 'localVideo.tab'); return label; };
    const suffix = `（${label}）`;
    assert.deepEqual(exportPreviewModel(data, 'history', translate), {count: 2, titles: [title + suffix, 'Online']});
    assert.deepEqual(exportPreviewModel(data, 'played', translate), {count: 2, titles: [title + suffix, file.title + suffix]});
  }
  assert.deepEqual(exportPreviewModel({history: [network]}, 'history', () => assert.fail('unexpected lookup')),
    {count: 1, titles: ['Online']});
});

test('restricted played export uses the visible summary even when no previous play can be rated', () => {
  const {exportPreviewModel, syncExportActions} = createRequire(import.meta.url)('../static/export-download.js');
  for (const count of [5, 0]) {
    const played_export_preview = {count, titles: count ? ['First', 'Second'] : []};
    const data = {played_export_preview, session_played: [], history: [{title: 'History'}]};
    const model = exportPreviewModel(data, 'played');
    assert.deepEqual(model, played_export_preview);
    assert.deepEqual(exportPreviewModel(data, 'history'), {count:1, titles:['History']});
    assert.equal(exportPreviewModel(data, 'played-past.json'), null);
    const buttons = ['image','csv'].map(() => ({disabled:true, dataset:{exportEmpty:'true'}, getAttribute: () => null}));
    syncExportActions(buttons, model);
    assert.deepEqual(buttons.map(button => button.disabled), [!count, !count]);
  }
});

test('desktop console keeps the original title and uses the whole stage for pending songs',
  {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop');
    await fixture(page);
    const titleAxis = () => page.locator('#current-title').evaluate(node => {
      const r=node.getBoundingClientRect(),style=getComputedStyle(node);
      return [r.x,r.y,style.fontSize,style.lineHeight];
    });
    const local = await titleAxis();
    await page.evaluate(() => {
      state.presentationSession = {...state.presentationSession, mode: 'localDualScreen', phase: 'active'};
      applyPresentationCompositionDom(state.presentationSession.generation, 'stageOnly');
      window.run4Media = document.createElement('video'); elements.playerFrame.appendChild(window.run4Media);
      renderCurrentPresentationScene(); renderPresentationHostSurface();
    });
    await page.locator('#work-rail-queue').click();
    const measure = () => page.evaluate(() => {
      const root = elements.presentationHostAnnouncement;
      const list = root.querySelector('.presentation-host-next-song-overlay');
      const rect = node => { const r = node.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height}; };
      const rows = [...list.querySelectorAll('.player-delay-now-row, .player-delay-list-row')].map(row => ({
        title: rect(row.querySelector('.player-delay-song-title')), requester: rect(row.querySelector('.player-delay-requester')),
        duration: rect(row.querySelector('.player-delay-duration')), row: rect(row),
        align: getComputedStyle(row.querySelector('.player-delay-duration')).textAlign,
      }));
      return {root: rect(root), list: rect(list), rows,
        duplicate: Boolean(root.querySelector('.presentation-host-now, .vinyl-disc')),
        countdown: getComputedStyle(list.querySelector('.player-delay-countdown')).display,
        title: document.querySelector('#current-title').textContent,
        singer: document.querySelector('#stage-context-singer').textContent,
        next: getComputedStyle(document.querySelector('.stage-context-next')).display,
        covers: [...list.querySelectorAll('.player-delay-cover')].map(n => n.getAttribute('src')),
        media: window.run4Media.isConnected && window.run4Media.parentElement === elements.playerFrame};
    });
    for (const theme of THEMES) {
      await page.evaluate(theme => { applyTheme(theme); renderPresentationHostSurface(); }, theme);
      const result = await measure();
      assert.deepEqual(await titleAxis(), local);
      assert.deepEqual([result.duplicate,result.next,result.countdown], [false,'none','none']);
      assert.ok(Math.abs(result.list.width-result.root.width)<1);
      assert.match(result.title, /夜风列车/);
      assert.equal(result.singer, '小夏');
      assert.deepEqual(result.covers, [null,null,null]);
      assert.equal(result.rows.length, 3);
      for (const row of result.rows) {
        assert.ok(row.requester.left >= row.title.right - 1 && row.requester.right <= row.duration.left + 1, JSON.stringify(row));
        assert.ok(row.duration.left >= row.title.right - 1 && row.duration.right <= row.row.right + 0.5);
        assert.equal(row.align, 'right');
      }
    }
    await page.evaluate(() => { applyPlaybackAmbience(true, {persist: false}); renderPresentationHostSurface(); });
    const ambient = await measure();
    assert.deepEqual(ambient.covers.map(url => new URL(url).pathname), ['/pic/cat_1.jpg','/pic/cat_3.jpg','/pic/cat_4.jpg']);
    await page.evaluate(() => {
      state.data.playlist[0].cover_url = location.origin+'/pic/missing-cover.jpg';
      renderPresentationHostSurface();
    });
    await page.waitForFunction(() => {
      const node = elements.presentationHostAnnouncement.querySelector('.player-delay-now-row .player-delay-cover');
      return node.src.endsWith('missing-cover.jpg') && node.hidden && !node.parentElement.classList.contains('has-cover');
    });
    await page.evaluate(() => { applyPlaybackAmbience(false, {persist: false}); renderPresentationHostSurface(); });
    assert.deepEqual((await measure()).covers, [null,null,null]);
    for (const [width, height] of [[900, 700], [700, 600], [760, 900]]) {
      await page.setViewportSize({width, height});
      const narrow = await measure();
      assert.ok(Math.abs(narrow.list.left - narrow.root.left) < 1);
      assert.ok(narrow.list.right <= narrow.root.right + 0.5);
      assert.equal(narrow.media, true);
    }
    // A longer queue fills the stage with whole rows and counts itself again.
    for (const [width, height, least] of [[1920, 1080, 6], [1440, 900, 4], [900, 700, 4], [700, 600, 3]]) {
      await page.setViewportSize({width, height});
      // The stage takes its new size in the frame after the window's.
      await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(done)))));
      const rows = await page.evaluate(count => {
        const [first] = window.run4Playlist ??= state.data.playlist;
        state.data.playlist = Array.from({length: count}, (_, n) => ({...first, id: `long-${n}`, item_incarnation_id: `long-${n}`,
          display_title: n % 2 ? '星屑のメロディー' : '一首歌名很长需要排成两行才能完整显示的歌曲 双语字幕 卡拉OK 伴奏修复版'}));
        renderPresentationHostSurface();
        const root = elements.presentationHostAnnouncement, list = root.querySelector('.player-delay-list');
        const box = node => node.getBoundingClientRect(), room = box(list);
        return [root.querySelector('.player-delay-now-row'), ...list.querySelectorAll('.player-delay-list-row')]
          .filter(row => box(row).left < room.right).map(row => [box(row).bottom <= box(root).bottom && box(row.querySelector('.player-delay-song-title')).bottom <= box(row).bottom,
            row.querySelector('.queue-badge-label').textContent]);
      }, 10);
      assert.ok(rows.length >= least, `${width}x${height} shows ${rows.length} songs`);
      assert.deepEqual(rows, rows.map((_, n) => [true, String(n + 1)]));
    }
    await page.evaluate(() => { state.data.playlist = window.run4Playlist; renderPresentationHostSurface(); });
    await page.setViewportSize({width: 1440, height: 900});
    const restored = await measure();
    assert.ok(Math.abs(restored.list.width-restored.root.width)<1);
    assert.equal(restored.media, true, 'presentation changes never move media');
  });

test('plain quick request keeps form order, control geometry and text through busy states',
  {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop');
    let release;
    await page.route('**/api/playlist/add', async route => {
      await new Promise(resolve => { release = resolve; });
      await route.fulfill({status: 400, json: {ok: false, error: '链接无效'}});
    });
    await page.locator('#work-rail-request').click();
    await page.locator('[data-request-view="quick"]').click();
    const measure = () => page.evaluate(() => {
      const rect = node => { const r = node.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height}; };
      const form = document.getElementById('add-form'), panel = document.getElementById('request-quick-panel');
      const submit = document.querySelector('#add-form button[type="submit"]'), next = document.getElementById('queue-next-button');
      const icon = node => { const style = getComputedStyle(node, '::before'); return {mask: style.webkitMaskImage || style.maskImage, width: parseFloat(style.width)}; };
      const probe = document.createElement('input'); probe.style.height = 'var(--host-control-height)'; probe.style.fontSize = 'var(--host-control-font-size)';
      panel.appendChild(probe); const control = {height: parseFloat(getComputedStyle(probe).height), font: getComputedStyle(probe).fontSize}; probe.remove();
      return {form: rect(form), panel: rect(panel),
        order: [...document.querySelectorAll('#requester-select, #url-input, #add-form button[type="submit"], #queue-next-button')].map(node => rect(node)),
        submit: {...rect(submit), font: getComputedStyle(submit).fontSize, text: submit.textContent, busy: submit.getAttribute('aria-busy'), icon: icon(submit)},
        next: {...rect(next), font: getComputedStyle(next).fontSize, icon: icon(next)}, control,
        decorated: Boolean(document.querySelector('.quick-request-ticket,.quick-request-pressing')),
        scroll: panel.scrollWidth <= panel.clientWidth};
    });
    for (const [width, height] of [[1440, 900], [900, 700], [700, 600]]) {
      await page.setViewportSize({width, height});
      for (const theme of THEMES) {
        await page.evaluate(theme => applyTheme(theme), theme);
        const result = await measure();
        assert.equal(result.decorated, false);
        assert.ok(result.form.left >= result.panel.left - 0.5 && result.form.right <= result.panel.right + 0.5, JSON.stringify(result));
        assert.equal(result.scroll, true, `${width}x${height}: no horizontal overflow`);
        const [select, url, submit, next] = result.order;
        assert.ok(select.bottom <= url.top && url.bottom <= submit.top, 'requester, link, then actions');
        assert.ok(Math.abs(submit.top - next.top) < 1 && submit.right <= next.left, 'request stays before queue-next');
        for (const control of [select, url, submit, next]) assert.equal(control.height, result.control.height, 'ordinary 44px controls');
        assert.equal(result.submit.font, result.control.font, 'fonts are unchanged');
        assert.equal(result.next.font, result.control.font);
        for (const icon of [result.submit.icon, result.next.icon]) {
          assert.equal(icon.mask, 'none');
        }
      }
    }
    await page.setViewportSize({width: 1440, height: 900});
    await page.locator('#url-input').fill('https://www.bilibili.com/video/BV1xx411c7mD');
    await page.locator('#add-form button[type="submit"]').click();
    await page.waitForFunction(() => document.querySelector('#add-form button[type="submit"]').getAttribute('aria-busy') === 'true');
    const busy = await measure();
    assert.equal(busy.submit.text, await page.evaluate(() => t('search.adding')));
    assert.equal(busy.submit.icon.mask, 'none');
    release();
    await page.waitForFunction(() => !document.querySelector('#add-form button[type="submit"]').hasAttribute('aria-busy'));
    const settled = await measure();
    assert.equal(settled.submit.text, await page.evaluate(() => t('request.submit')));
    assert.equal(settled.submit.icon.mask, 'none');
  });

test('phone Host keeps its original quick request, console and tools layout', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'phone', {width: 393, height: 736});
  await page.locator('[data-android-page="request"]').click();
  const result = await page.evaluate(() => ({
    wrappers: [...document.querySelectorAll('.quick-request-ticket, .quick-request-ticket-head, .quick-request-ticket-stub')]
      .map(node => getComputedStyle(node).display),
    hidden: [...document.querySelectorAll('.quick-request-pressing, .quick-request-wave, .output-route-figure, .presentation-host-now')]
      .map(node => getComputedStyle(node).display),
    form: getComputedStyle(document.getElementById('add-form')).flexShrink,
    icons: [...document.querySelectorAll('#add-form .ui-icon')].map(node => getComputedStyle(node, '::before').display),
  }));
  assert.deepEqual(result.wrappers, []);
  assert.deepEqual(result.hidden, []);
  assert.equal(result.form, '0', 'the native phone rule still keeps the form at its natural height');
  assert.deepEqual(result.icons, [], 'phone form actions keep their plain labels');
});

test('desktop casting settings keep compact insets', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await page.locator('#work-rail-settings').click();
  await page.locator('#cast-preferences').waitFor({state: 'visible'});
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    assert.equal(await page.locator('.output-route-figure').count(),0);
    const card = await page.locator('.cast-settings-card').evaluate(n => {
      const s=getComputedStyle(n);
      return [s.paddingTop,s.paddingBottom,n.getBoundingClientRect().height];
    });
    assert.deepEqual(card.slice(0,2),['7px','7px']);
    assert.ok(card[2]>=44);
  }
  assert.equal(await page.locator('#cast-preferences-title').innerText(), await page.evaluate(() => t('cast.preferencesTitle')));
  assert.ok(await page.locator('label[for="ear-monitor-host-toggle"]').isVisible());
});

test('phone-access headings and song detail actions carry small icons; compact cards do not',
  {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop', {theme: 'dark'});
    await page.locator('#remote-mini-trigger').click();
    const titles = await page.evaluate(() => [...document.querySelectorAll('#remote-mini-popover .remote-access-heading .presentation-device-icon')].map(node => {
      const before = getComputedStyle(node, '::before'), box = node.getBoundingClientRect();
      return {mask: before.webkitMaskImage || before.maskImage, width: parseFloat(before.width), box: [box.width, box.height],
      color: before.backgroundColor, text: getComputedStyle(node).color};
    }));
    assert.equal(titles.length, 2);
    for (const title of titles) {
      assert.match(title.mask, /svg/);
      assert.deepEqual([title.width, title.box], [20, [36, 36]], 'the picture of the menu rows');
      assert.equal(title.color, title.text, 'the glyph takes the color of its picture');
    }
    const compact = await page.evaluate(() => [...document.querySelectorAll('.remote-access-title')]
      .filter(node => !node.closest('#remote-mini-popover'))
      .map(node => getComputedStyle(node, '::before').content));
    assert.ok(compact.length > 0 && compact.every(content => content === 'none'), 'compact access cards keep their text only');
    await page.route('**/api/catalog/search*', route => route.fulfill({json: {ok: true, data: {has_more: false, matched_count: 1,
      items: [{bvid: 'BV1run4icon01', url: 'https://www.bilibili.com/video/BV1run4icon01', title: '夏日来信', owner_name: '七色电台', duration: 240}]}}}));
    await page.keyboard.press('Escape');
    await page.locator('#work-rail-request').click();
    await page.locator('[data-request-view="search"]').click();
    await page.locator('#shared-search-query').fill('夏日');
    await page.locator('#shared-search-button').click();
    await page.locator('#shared-search-results .search-result-item').first().click();
    const actions = page.locator('.song-detail-actions');
    await actions.waitFor();
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map(animation => animation.finished)));
    const detail = await actions.evaluate(row => [...row.querySelectorAll('button')].map(button => {
      const before = getComputedStyle(button, '::before'), r = button.getBoundingClientRect();
      return {mask: before.webkitMaskImage || before.maskImage, top: r.top, height: r.height, text: button.textContent};
    }));
    assert.equal(detail.length, 2);
    assert.ok(Math.abs(detail[0].top - detail[1].top) < 1, 'the actions stay on one row');
    for (const button of detail) {
      assert.match(button.mask, /svg/);
      assert.ok(button.height >= 44);
    }
  });

test('clearing a list asks below its button, so the count and the button stay in view', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await fixture(page);
  for (const [rail, button] of [['#work-rail-queue', '#clear-playlist-button'], ['#work-rail-history', '#clear-history-button']]) {
    await page.locator(rail).click();
    // The panel moves into place, and the question opens where its button is at that moment.
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map(animation => animation.finished)));
    await page.locator(button).click();
    await page.locator('#confirm-popover').waitFor();
    const box = await page.evaluate(selector => {
      const popover = document.getElementById('confirm-popover');
      popover.getAnimations({subtree: true}).forEach(animation => animation.finish());
      const a = document.querySelector(selector).getBoundingClientRect(), b = popover.getBoundingClientRect();
      return {gap: b.top - a.bottom, right: b.right - a.right};
    }, button);
    assert.ok(box.gap >= 8 && box.gap <= 12 && Math.abs(box.right) < 1, `${button} ${JSON.stringify(box)}`);
    await page.keyboard.press('Escape');
    await page.locator('#confirm-popover').waitFor({state: 'hidden'});
  }
});

test('desktop export confirmation previews the range in export order and marks CSV and image', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await fixture(page);
  await page.locator('#work-rail-history').click();
  await page.locator('#history-export-button').click();
  const preview = page.locator('#confirm-popover .export-preview');
  const read = () => page.evaluate(() => {
    const popover = document.getElementById('confirm-popover'), node = popover.querySelector('.export-preview');
    const field = document.getElementById('confirm-source-field'), page = document.getElementById('confirm-page-size-field');
    const rect = element => element.getBoundingClientRect();
    const icon = button => { const style = getComputedStyle(button, '::before'); return style.webkitMaskImage || style.maskImage; };
    return {hidden: node.hidden, count: node.querySelector('.export-preview-count').textContent,
      entries: [...node.querySelectorAll('.export-preview-entry')].filter(entry => !entry.hidden).map(entry => entry.textContent),
      between: rect(field).bottom <= rect(node).top && rect(node).bottom <= rect(page).top,
      inside: rect(node).left >= rect(popover).left && rect(node).right <= rect(popover).right,
      width: rect(popover).width,
      icons: [icon(document.getElementById('confirm-secondary')), icon(document.getElementById('confirm-ok'))]};
  });
  await preview.waitFor();
  let result = await read();
  assert.deepEqual([result.count, result.entries], ['2 首歌曲', ['本场第一首', '本场第二首']], 'this session in play order');
  assert.equal(result.between, true, 'the range check sits between range and page size');
  assert.equal(result.inside, true);
  assert.ok(result.width <= 420.5, 'the export exception keeps its 420px width');
  for (const icon of result.icons) assert.match(icon, /svg/, 'CSV and image actions carry their glyphs');
  await page.locator('#confirm-source').selectOption('history');
  result = await read();
  assert.deepEqual([result.count, result.entries], ['4 首歌曲', ['最早', '中间']], 'all history in export order');
  await page.evaluate(() => {
    const option = document.createElement('option'); option.value = 'played-2026-12-01_20-00.json'; option.textContent = 'old';
    document.getElementById('confirm-source').appendChild(option);
  });
  await page.locator('#confirm-source').selectOption('played-2026-12-01_20-00.json');
  assert.equal((await read()).hidden, true, 'archived sessions have no local preview');
  // A range known to be empty offers no format; an archived one, whose count is unknown, still does.
  const formats = () => page.evaluate(() => ['confirm-secondary', 'confirm-ok'].map(id => document.getElementById(id).disabled));
  assert.deepEqual(await formats(), [false, false]);
  await page.evaluate(() => { state.data.history = []; state.data.session_requests = []; state.data.played_history = []; });
  await page.locator('#confirm-source').selectOption('history');
  assert.deepEqual([(await read()).count, await formats()], ['0 首歌曲', [true, true]]);
  await page.locator('#confirm-source').selectOption('played-2026-12-01_20-00.json');
  assert.deepEqual(await formats(), [false, false]);
  // Changing to the empty range while another one is being saved does not open it afterwards.
  await page.evaluate(() => { window.__download = downloadHistoryExport; downloadHistoryExport = () => new Promise(done => { window.__settle = () => done(false); }); });
  await page.locator('#confirm-secondary').click();
  await page.locator('#confirm-source').selectOption('history');
  await page.evaluate(async () => { window.__settle(); await new Promise(done => setTimeout(done, 50)); downloadHistoryExport = window.__download; });
  assert.deepEqual(await formats(), [true, true], 'the range stays closed after the export');
  await page.evaluate(() => { closeConfirm(); openConfirm({type: 'clear-history', title: 'x', message: 'x'}); });
  assert.equal(await page.locator('#confirm-ok').isEnabled(), true, 'another question keeps its own action');
  await page.evaluate(() => closeConfirm());
  await page.waitForFunction(() => !state.confirmIntent);
  await page.evaluate(() => openConfirm({type: 'reset-player', message: 'x', x: 100, y: 100}));
  const plain = await page.evaluate(() => ({preview: document.querySelector('#confirm-popover .export-preview')?.hidden ?? true,
    ok: getComputedStyle(document.getElementById('confirm-ok'), '::before').content}));
  assert.deepEqual(plain, {preview: true, ok: 'none'}, 'other confirmations keep their plain actions');
});

test('Remote export dialog shares the range check at 360px', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'remote', {width: 360, height: 740});
  await fixture(page);
  for (const theme of THEMES) {
    await page.evaluate(theme => { applyTheme(theme); openHistoryExportDialog(); }, theme);
    const preview = page.locator('#history-export-dialog .export-preview');
    await preview.waitFor();
    const result = await page.evaluate(() => {
      const dialog = document.getElementById('history-export-dialog'), node = dialog.querySelector('.export-preview');
      const rect = element => element.getBoundingClientRect();
      const source = rect(document.getElementById('history-export-source')), size = rect(document.getElementById('history-export-page-size'));
      return {count: node.querySelector('.export-preview-count').textContent,
        entries: [...node.querySelectorAll('.export-preview-entry')].filter(entry => !entry.hidden).map(entry => entry.textContent),
        order: source.bottom <= rect(node).top && rect(node).bottom <= size.top,
        inside: rect(node).left >= rect(dialog).left && rect(node).right <= rect(dialog).right,
        overflow: document.documentElement.scrollWidth > innerWidth,
        icons: ['history-export-csv-button', 'history-export-image-button'].map(id => {
          const style = getComputedStyle(document.getElementById(id), '::before'); return style.webkitMaskImage || style.maskImage; })};
    });
    assert.deepEqual([result.count, result.entries], ['2 首歌曲', ['本场第一首', '本场第二首']], theme);
    assert.equal(result.order, true, `${theme}: one column reads range, check, page size`);
    assert.equal(result.inside, true);
    assert.equal(result.overflow, false);
    for (const icon of result.icons) assert.match(icon, /svg/);
    await page.locator('#history-export-source').selectOption('history');
    assert.equal(await preview.locator('.export-preview-count').textContent(), '4 首歌曲');
    const formats = () => page.evaluate(() => ['csv', 'image'].map(kind => document.getElementById(`history-export-${kind}-button`).disabled));
    const empty = await page.evaluate(() => { const data = state.data; state.data = {...data, history: [], session_requests: []}; syncHistoryExportPreview(); const out = ['csv', 'image'].map(kind => document.getElementById(`history-export-${kind}-button`).disabled); state.data = data; syncHistoryExportPreview(); return out; });
    assert.deepEqual([empty, await formats()], [[true, true], [false, false]], 'a range known to be empty offers no format');
    const after = await page.evaluate(async () => {
      const download = downloadHistoryExport, data = state.data, out = () => ['csv', 'image'].map(kind => document.getElementById(`history-export-${kind}-button`).disabled);
      let settle; downloadHistoryExport = () => new Promise(done => { settle = () => done(false); });
      document.getElementById('history-export-csv-button').click();
      state.data = {...data, history: [], session_requests: []}; syncHistoryExportPreview();
      settle(); await new Promise(done => setTimeout(done, 50));
      const closed = out(); downloadHistoryExport = download; state.data = data; syncHistoryExportPreview();
      return [closed, out()];
    });
    assert.deepEqual(after, [[true, true], [false, false]], 'the empty range stays closed after an export of another one');
    await page.evaluate(() => closeHistoryExportDialog({restoreFocus: false}));
    await page.waitForFunction(() => !document.getElementById('history-export-dialog').open);
    await page.evaluate(() => { document.getElementById('history-export-source').value = 'played'; });
  }
});

for (const kind of ['desktop', 'remote']) {
  for (const reducedMotion of ['no-preference', 'reduce']) {
    test(`${kind} first-page search wait uses the result grid and ends on reply or error (${reducedMotion})`,
      {skip, timeout: 120000}, async t => {
        const {page} = await open(t, kind, kind === 'remote' ? {width: 360, height: 740, reducedMotion} : {reducedMotion});
        let release, fail = false;
        await page.route('**/api/catalog/search*', async route => {
          await new Promise(resolve => { release = resolve; });
          if (fail) return route.fulfill({status: 503, json: {ok: false, error: '共享曲库暂时不可用'}});
          return route.fulfill({json: {ok: true, data: {has_more: false, matched_count: 2, items: ['一', '二'].map((title, index) => ({
            bvid: `BV1run4wait0${index}`, url: `https://www.bilibili.com/video/BV1run4wait0${index}`, title, owner_name: 'UP'}))}}});
        });
        if (kind === 'desktop') {
          await page.locator('#work-rail-request').click();
          await page.locator('[data-request-view="search"]').click();
        } else {
          await page.locator('[data-remote-request-view="search"]').click();
          await page.locator('[data-remote-search-mode="shared"]').click();
        }
        const read = () => page.evaluate(() => {
          const results = document.getElementById('shared-search-results');
          const waiting = document.querySelector('.search-wait');
          return {waiting: Boolean(waiting), visibility: waiting && getComputedStyle(waiting).visibility,
            cards: waiting ? waiting.querySelectorAll('.search-wait-card').length : 0,
            bars: waiting ? waiting.querySelectorAll('.search-wait-card:first-child .search-wait-bars > i').length : 0,
            otherBars: waiting ? waiting.querySelectorAll('.search-wait-card:not(:first-child) .search-wait-bars').length : 0,
            moving: waiting ? waiting.getAnimations({subtree: true}).filter(animation => animation.animationName === 'search-wait-sound').length : 0,
            columns: waiting && getComputedStyle(waiting).gridTemplateColumns, resultColumns: getComputedStyle(results).gridTemplateColumns,
            resultsDisplay: getComputedStyle(results).display, hidden: waiting?.getAttribute('aria-hidden'),
            items: results.querySelectorAll('.search-result-item').length};
        });
        // Remote keeps earlier results on screen while a new search loads, so the
        // first-page wait is checked from an empty grid: error first, then a reply.
        for (const outcome of ['error', 'reply']) {
          fail = outcome === 'error';
          await page.locator('#shared-search-query').fill(`等待${outcome}`);
          await page.locator('#shared-search-button').click();
          const early = await read();
          assert.equal(early.waiting, true);
          assert.equal(early.visibility, 'hidden', 'a fast reply never flashes the outlines');
          await page.waitForTimeout(450);
          const waiting = await read();
          assert.equal(waiting.visibility, 'visible');
          assert.equal(waiting.cards, 4);
          assert.equal(waiting.bars, 9, 'only the first outline carries the short bars');
          assert.equal(waiting.otherBars, 0);
          assert.equal(waiting.moving, reducedMotion === 'reduce' ? 0 : 9, 'reduced motion keeps the bars still');
          assert.equal(waiting.resultsDisplay, 'none');
          assert.equal(waiting.hidden, 'true');
          release();
          await page.waitForFunction(() => !document.querySelector('.search-wait'));
          const done = await read();
          assert.equal(done.waiting, false, `${outcome} ends the wait`);
          if (outcome === 'reply') assert.equal(done.items, 2);
        }
      });
  }
}

for (const kind of ['library', 'remote']) test(`${kind === 'library' ? 'desktop' : kind} local library search shows the same outlines from an empty grid only`, {skip, timeout: 120000}, async t => {
  const {page} = await open(t, kind, kind === 'remote' ? {width: 360, height: 740} : {});
  let release;
  await page.route('**/api/gatcha/search*', async route => {
    await new Promise(resolve => { release = resolve; });
    return route.fulfill({json: {ok: true, data: {has_more: false, matched_count: 1, items: [{bvid: 'BV1run4local0', url: 'https://www.bilibili.com/video/BV1run4local0', title: '一', owner_name: 'UP'}]}}});
  });
  if (kind === 'library') {
    assert.notEqual(await page.evaluate(() => state.data.capabilities?.local_videos), 1, 'local videos replace this search');
    await page.locator('#work-rail-request').click();
    await page.locator('[data-request-view="search"]').click();
    await page.locator('[data-search-mode="local"]').click();
  } else {
    await page.locator('[data-remote-request-view="search"]').click();
    await page.locator('[data-remote-search-mode="local"]').click();
  }
  const read = () => page.evaluate(() => {
    const waiting = [...document.querySelectorAll('.search-wait')].find(node => node.getClientRects().length);
    return [waiting ? getComputedStyle(waiting).visibility : '', document.querySelectorAll('#search-results .search-result-item').length];
  });
  for (const expected of [['visible', 0], ['', 1]]) {
    await page.locator('#search-query').fill('一');
    await page.locator('#search-button').click();
    // The outlines appear by a delayed animation, so a busy machine shows them later; none may appear over earlier results.
    if (expected[0]) await page.waitForFunction(() => [...document.querySelectorAll('.search-wait')].some(node => node.checkVisibility({visibilityProperty: true})));
    else await page.waitForTimeout(450);
    assert.deepEqual(await read(), expected, 'earlier results stay on screen instead');
    release();
    await page.waitForFunction(() => !document.getElementById('search-button').disabled);
    assert.deepEqual(await read(), ['', 1]);
  }
});

test('desktop search outlines occupy the same grid tracks as the results', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  let release;
  await page.route('**/api/catalog/search*', async route => {
    await new Promise(resolve => { release = resolve; });
    await route.fulfill({json: {ok: true, data: {has_more: false, matched_count: 4, items: ['一', '二', '三', '四'].map((title, index) => ({
      bvid: `BV1run4grid0${index}`, url: `https://www.bilibili.com/video/BV1run4grid0${index}`, title, owner_name: 'UP'}))}}});
  });
  await page.locator('#work-rail-request').click();
  await page.locator('[data-request-view="search"]').click();
  await page.locator('#shared-search-query').fill('网格');
  await page.locator('#shared-search-button').click();
  await page.waitForTimeout(450);
  const outline = await page.evaluate(() => [...document.querySelectorAll('.search-wait-card')].map(card => {
    const r = card.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top), Math.round(r.width)];
  }));
  // Only a screen reader gets the words: the button and the outlines show the search.
  const spoken = await page.locator('#shared-search-message').evaluate(node => [node.textContent.length > 0, node.getBoundingClientRect().height <= 1]);
  release();
  await page.locator('#shared-search-results .search-result-item').nth(3).waitFor();
  const cards = await page.evaluate(() => [...document.querySelectorAll('#shared-search-results .search-result-item')].map(card => {
    const r = card.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top), Math.round(r.width)];
  }));
  assert.deepEqual(outline.map(([left, top, width]) => [left, width]), cards.map(([left, top, width]) => [left, width]),
    'outlines use the result columns');
  assert.deepEqual(spoken, [true, true], 'the status takes no row');
  assert.ok(Math.abs(outline[0][1] - cards[0][1]) <= 1, 'the results appear where the outlines stood ' + JSON.stringify([outline[0], cards[0]]));
});

test('Remote song detail actions keep their icons and labels inside 360px in three languages', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'remote', {width: 360, height: 740});
  await page.route('**/api/catalog/search*', route => route.fulfill({json: {ok: true, data: {has_more: false, matched_count: 1,
    items: [{bvid: 'BV1run4detl01', url: 'https://www.bilibili.com/video/BV1run4detl01', title: '夏日来信 · 双语字幕版', owner_name: '七色电台', duration: 240}]}}}));
  await page.locator('[data-remote-request-view="search"]').click();
  await page.locator('[data-remote-search-mode="shared"]').click();
  await page.locator('#shared-search-query').fill('夏日');
  await page.locator('#shared-search-button').click();
  await page.locator('#shared-search-results .search-result-item').first().click();
  await page.locator('.song-detail-actions').waitFor();
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    await page.evaluate(() => Promise.allSettled(document.getAnimations().map(animation => animation.finished)));
    const result = await page.locator('.song-detail-actions').evaluate(row => {
      const card = row.closest('.song-detail-card').getBoundingClientRect();
      return [...row.querySelectorAll('button')].map(button => {
        const r = button.getBoundingClientRect(), before = getComputedStyle(button, '::before');
        return {left: r.left, right: r.right, cardLeft: card.left, cardRight: card.right, height: r.height,
          clipped: button.scrollWidth > button.clientWidth + 1, mask: before.webkitMaskImage || before.maskImage, text: button.textContent};
      });
    });
    for (const button of result) {
      assert.match(button.mask, /svg/, `${language}: ${button.text}`);
      assert.ok(button.left >= button.cardLeft && button.right <= button.cardRight, `${language}: ${JSON.stringify(button)}`);
      assert.equal(button.clipped, false, `${language}: the label is not cut off`);
      assert.ok(button.height >= 44);
    }
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  }
});

test('Remote export actions keep both labels inside their equal columns in three languages', {skip, timeout: 180000}, async t => {
  const {page} = await open(t, 'remote', {width: 360, height: 740});
  await fixture(page);
  let release;
  await page.route('**/api/playlist/export*', async route => {
    await new Promise(resolve => { release = resolve; });
    await route.fulfill({status: 503, json: {ok: false, error: '导出失败'}});
  });
  for (const width of [360, 420]) {
    await page.setViewportSize({width, height: 740});
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => { setLanguage(language); openHistoryExportDialog(); }, language);
      await page.locator('#history-export-image-button').waitFor();
      await page.evaluate(() => Promise.allSettled(document.getAnimations().map(animation => animation.finished)));
      // Text bounds of each label, independent of the button box (the page CSP
      // forbids injected helpers, so the measurement stays inline).
      const measure = () => page.evaluate(() => ['history-export-csv-button', 'history-export-image-button'].map(id => {
        const button = document.getElementById(id), range = document.createRange();
        range.selectNodeContents(button);
        const text = range.getBoundingClientRect(), box = button.getBoundingClientRect(), before = getComputedStyle(button, '::before');
        return {text: button.textContent, left: text.left - box.left, right: box.right - text.right, height: box.height,
          clipped: button.scrollWidth > button.clientWidth, busy: button.getAttribute('aria-busy'),
          icon: before.display !== 'none' && before.content !== 'none'};
      }));
      const states = [['ready', await measure()]];
      await page.locator('#history-export-image-button').click();
      await page.waitForFunction(() => document.getElementById('history-export-image-button').getAttribute('aria-busy') === 'true');
      states.push(['busy', await measure()]);
      release();
      await page.waitForFunction(() => !document.getElementById('history-export-image-button').hasAttribute('aria-busy'));
      for (const [label, buttons] of states) {
        for (const button of buttons) {
          const where = `${width}/${language}/${label}: ${JSON.stringify(button)}`;
          assert.ok(button.left >= 0 && button.right >= 0, `label stays inside the button ${where}`);
          assert.equal(button.clipped, false, where);
          assert.ok(button.height >= 44, where);
          assert.equal(button.icon, width >= 400, `glyphs only where both labels fit beside them ${where}`);
        }
        assert.equal(buttons[0].text.length > 0 && buttons[1].text.length > 0, true);
      }
      await page.evaluate(() => closeHistoryExportDialog({restoreFocus: false}));
      await page.waitForFunction(() => !document.getElementById('history-export-dialog').open);
    }
  }
});

test('the desktop runtime sliders have names', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await page.locator('#cache-settings-toggle').click();
  for (const [language, names] of Object.entries({zh: ['缓存数量', '切歌延迟（秒）'], en: ['Cache count', 'Skip delay (s)'], ja: ['キャッシュ数', 'スキップ遅延（秒）']})) {
    await page.evaluate(language => setLanguage(language), language);
    for (const name of names) assert.equal(await page.getByRole('slider', {name, exact: true}).count(), 1, `${language} ${name}`);
  }
});

test('help icons and small accent text stay readable in every theme', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await page.locator('#work-rail-settings').click();
  await page.locator('#announcements-status').evaluate(node => { node.textContent = '已更新'; });
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await page.waitForFunction(() => !document.getAnimations().some(animation => animation.playState === 'running' && animation.transitionProperty));
    const low = await page.evaluate(() => {
      const parse = value => { const [r, g, b, a = 1] = value.match(/[\d.]+/g).map(Number); return [r, g, b, a]; };
      const over = ([r, g, b, a], base) => [r, g, b].map((v, n) => v * a + base[n] * (1 - a));
      const light = rgb => rgb.map(v => v / 255).map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
        .reduce((sum, v, n) => sum + v * [0.2126, 0.7152, 0.0722][n], 0);
      const contrast = node => {
        const layers = [];
        for (let at = node; at; at = at.parentElement) {
          layers.unshift(parse(getComputedStyle(at).backgroundColor));
          if (layers[0][3] === 1) break;
        }
        const base = layers.reduce((base, layer) => over(layer, base), document.documentElement.dataset.theme === 'light' ? [255, 255, 255] : [0, 0, 0]);
        const style = getComputedStyle(node), ink = parse(style.color); ink[3] *= Number(style.opacity);
        const [a, b] = [light(over(ink, base)), light(base)];
        return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
      };
      const help = [...document.querySelectorAll('.cache-advanced-info-button')].filter(node => node.getClientRects().length);
      return [...help.map(node => [node.getAttribute('aria-describedby'), contrast(node), 3]),
        ['announcements', contrast(document.getElementById('announcements-status')), 4.5]].filter(([, value, least]) => value < least);
    });
    assert.deepEqual(low, [], theme);
  }
});

test('desktop dual-screen console keeps a long requester in the stage title', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await fixture(page);
  // A short name stays whole in a narrow window; the next song gives way first.
  await page.setViewportSize({width: 700, height: 600});
  assert.deepEqual(await page.evaluate(() => {
    state.data.playlist[0].display_title = '很长的下一首歌名'.repeat(8);
    renderStageContext(state.data.current_item, state.data.playlist);
    const cut = selector => { const node = document.querySelector(selector); return node.scrollWidth > node.clientWidth; };
    return [cut('#stage-context-singer'), cut('.stage-context-next')];
  }), [false, true]);
  await page.evaluate(() => {
    state.data.current_item = {...state.data.current_item, requester_name: 'M'.repeat(24)};
    renderStageContext(state.data.current_item,state.data.playlist);
    state.presentationSession = {...state.presentationSession, mode: 'localDualScreen', phase: 'active'};
    applyPresentationCompositionDom(state.presentationSession.generation, 'stageOnly');
    renderCurrentPresentationScene(); renderPresentationHostSurface();
  });
  await page.locator('#work-rail-queue').click();
  const seen = new Set();
  for (const [width, height] of [[1440, 900], [1180, 800], [1024, 768], [900, 700]]) {
    await page.setViewportSize({width, height});
    const result = await page.evaluate(() => {
      const name = document.querySelector('#stage-context-singer');
      const shown = name.getBoundingClientRect(), panel = name.closest('.panel-head').getBoundingClientRect();
      return {width:shown.width, inside:shown.left>=panel.left && shown.right<=panel.right+0.5,
        ellipsis:getComputedStyle(name).textOverflow, text:name.textContent};
    });
    assert.equal(result.text, 'M'.repeat(24));
    assert.ok(result.inside && result.width>0, JSON.stringify({width,result}));
    assert.equal(result.ellipsis,'ellipsis');
    seen.add(width);
  }
  assert.equal(seen.size,4);
});
