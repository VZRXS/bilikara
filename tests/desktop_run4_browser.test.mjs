// Rendered checks for the adopted desktop UI run-4 items on the real native Host
// (desktop) and the native alpha (Android phone Host and LAN Remote): the
// dual-screen console, the quick request ticket, output route figures, small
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

test('desktop dual-screen console places the current song beside the list and falls back on narrow stages',
  {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop');
    await fixture(page);
    await page.evaluate(() => {
      state.presentationSession = {...state.presentationSession, mode: 'localDualScreen', phase: 'active'};
      applyPresentationCompositionDom(state.presentationSession.generation, 'stageOnly');
      window.run4Media = document.createElement('video'); elements.playerFrame.appendChild(window.run4Media);
      renderCurrentPresentationScene(); renderPresentationHostSurface();
    });
    await page.locator('#work-rail-queue').click();
    const measure = () => page.evaluate(() => {
      const root = elements.presentationHostAnnouncement, now = root.querySelector('.presentation-host-now');
      const list = root.querySelector('.presentation-host-next-song-overlay');
      const rect = node => { const r = node.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height}; };
      const rows = [...list.querySelectorAll('.player-delay-now-row, .player-delay-list-row')].map(row => ({
        title: rect(row.querySelector('.player-delay-song-title')), requester: rect(row.querySelector('.player-delay-requester')),
        duration: rect(row.querySelector('.player-delay-duration')), row: rect(row),
        align: getComputedStyle(row.querySelector('.player-delay-duration')).textAlign,
      }));
      const sleeve = now.querySelector('.presentation-host-now-sleeve');
      return {display: getComputedStyle(now).display, root: rect(root), now: rect(now), list: rect(list), rows,
        title: now.querySelector('.presentation-host-now-title').textContent,
        singer: now.querySelector('.presentation-host-now-singer').textContent,
        tag: now.querySelector('.presentation-host-now-tag').textContent,
        sleeve: getComputedStyle(sleeve).display === 'none' ? '' : sleeve.getAttribute('src'),
        disc: getComputedStyle(now.querySelector('.vinyl-disc')).transform,
        listBackground: getComputedStyle(list).backgroundColor, ariaHidden: now.getAttribute('aria-hidden'),
        media: window.run4Media.isConnected && window.run4Media.parentElement === elements.playerFrame,
        expectedTitle: delayOverlayTitleForItem(state.data.current_item), tagText: t('player.tag')};
    });
    for (const theme of THEMES) {
      await page.evaluate(theme => { applyTheme(theme); renderPresentationHostSurface(); }, theme);
      const result = await measure();
      assert.equal(result.display, 'grid', `${theme}: the wide stage shows the current song`);
      assert.ok(Math.abs(result.now.width / result.root.width - 0.38) < 0.01, JSON.stringify(result.now));
      assert.ok(Math.abs(result.now.right - result.list.left) < 1, 'the list starts where the current song ends');
      assert.ok(result.list.right <= result.root.right + 0.5);
      assert.equal(result.title, result.expectedTitle);
      assert.equal(result.singer, '小夏');
      assert.equal(result.tag, result.tagText);
      assert.equal(result.ariaHidden, 'true', 'the stage header already names the current song');
      assert.equal(result.sleeve, '', 'without playback ambience only the CSS record is drawn');
      assert.equal(result.listBackground, 'rgba(0, 0, 0, 0)', 'one console surface behind both columns');
      assert.equal(result.rows.length, 3);
      for (const row of result.rows) {
        assert.ok(row.requester.top >= row.title.bottom - 1, `${theme}: requester sits below the title ${JSON.stringify(row)}`);
        assert.ok(row.duration.left >= row.title.right - 1 && row.duration.right <= row.row.right + 0.5);
        assert.equal(row.align, 'right');
      }
    }
    await page.evaluate(() => { applyPlaybackAmbience(true, {persist: false}); renderPresentationHostSurface(); });
    const ambient = await measure();
    assert.match(ambient.sleeve, /\/pic\/cat_2\.jpg$/, 'playback ambience loads the cover sleeve');
    assert.notEqual(ambient.disc, 'none', 'the record slides out from behind the sleeve');
    await page.evaluate(() => { applyPlaybackAmbience(false, {persist: false}); renderPresentationHostSurface(); });
    // Admission follows the actual stage, not the window: 620x280 container minimum.
    const seen = new Set();
    for (const [width, height] of [[900, 700], [700, 600], [760, 900]]) {
      await page.setViewportSize({width, height});
      const narrow = await measure();
      const wide = narrow.root.width >= 620 && narrow.root.height >= 280;
      seen.add(wide);
      assert.equal(narrow.display, wide ? 'grid' : 'none', `${width}x${height}: ${JSON.stringify(narrow.root)}`);
      if (wide) assert.ok(Math.abs(narrow.now.right - narrow.list.left) < 1);
      else assert.ok(Math.abs(narrow.list.left - narrow.root.left) < 1, 'a narrow stage keeps the original list');
      assert.ok(narrow.list.right <= narrow.root.right + 0.5);
      assert.equal(narrow.media, true);
    }
    assert.ok(seen.has(false), 'at least one narrow desktop window falls back to the list');
    await page.setViewportSize({width: 1440, height: 900});
    const restored = await measure();
    assert.equal(restored.display, 'grid');
    assert.equal(restored.media, true, 'presentation changes never move media');
  });

test('desktop quick request ticket keeps the form order, control geometry and icons through busy states',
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
      const ticket = document.querySelector('.quick-request-ticket'), head = document.querySelector('.quick-request-ticket-head');
      const stub = document.querySelector('.quick-request-ticket-stub'), panel = document.getElementById('request-quick-panel');
      const submit = document.querySelector('#add-form button[type="submit"]'), next = document.getElementById('queue-next-button');
      const icon = node => { const style = getComputedStyle(node, '::before'); return {mask: style.webkitMaskImage || style.maskImage, width: parseFloat(style.width)}; };
      const probe = document.createElement('input'); probe.style.height = 'var(--host-control-height)'; probe.style.fontSize = 'var(--host-control-font-size)';
      panel.appendChild(probe); const control = {height: parseFloat(getComputedStyle(probe).height), font: getComputedStyle(probe).fontSize}; probe.remove();
      return {ticket: rect(ticket), head: rect(head), panel: rect(panel), stubBorder: getComputedStyle(stub).borderTopStyle,
        order: [...document.querySelectorAll('#requester-select, #url-input, #add-form button[type="submit"], #queue-next-button')].map(node => rect(node)),
        submit: {...rect(submit), font: getComputedStyle(submit).fontSize, text: submit.textContent, busy: submit.getAttribute('aria-busy'), icon: icon(submit)},
        next: {...rect(next), font: getComputedStyle(next).fontSize, icon: icon(next)}, control,
        pressing: getComputedStyle(document.querySelector('.quick-request-pressing')).display,
        scroll: panel.scrollWidth <= panel.clientWidth};
    });
    for (const [width, height] of [[1440, 900], [900, 700], [700, 600]]) {
      await page.setViewportSize({width, height});
      for (const theme of THEMES) {
        await page.evaluate(theme => applyTheme(theme), theme);
        const result = await measure();
        assert.equal(result.stubBorder, 'dashed', `${width}/${theme}: the form sits on a ticket stub`);
        assert.equal(result.pressing, 'block');
        assert.ok(result.ticket.left >= result.panel.left - 0.5 && result.ticket.right <= result.panel.right + 0.5, JSON.stringify(result));
        assert.equal(result.scroll, true, `${width}x${height}: no horizontal overflow`);
        const [select, url, submit, next] = result.order;
        assert.ok(select.bottom <= url.top && url.bottom <= submit.top, 'requester, link, then actions');
        assert.ok(Math.abs(submit.top - next.top) < 1 && submit.right <= next.left, 'request stays before queue-next');
        for (const control of [select, url, submit, next]) assert.equal(control.height, result.control.height, 'ordinary 44px controls');
        assert.equal(result.submit.font, result.control.font, 'fonts are unchanged');
        assert.equal(result.next.font, result.control.font);
        for (const icon of [result.submit.icon, result.next.icon]) {
          assert.match(icon.mask, /svg/, 'a masked glyph precedes each action label');
          assert.equal(icon.width, 18);
        }
      }
    }
    await page.setViewportSize({width: 1440, height: 900});
    await page.locator('#url-input').fill('https://www.bilibili.com/video/BV1xx411c7mD');
    await page.locator('#add-form button[type="submit"]').click();
    await page.waitForFunction(() => document.querySelector('#add-form button[type="submit"]').getAttribute('aria-busy') === 'true');
    const busy = await measure();
    assert.equal(busy.submit.text, await page.evaluate(() => t('search.adding')));
    assert.match(busy.submit.icon.mask, /svg/, 'the busy label keeps its icon');
    release();
    await page.waitForFunction(() => !document.querySelector('#add-form button[type="submit"]').hasAttribute('aria-busy'));
    const settled = await measure();
    assert.equal(settled.submit.text, await page.evaluate(() => t('request.submit')));
    assert.match(settled.submit.icon.mask, /svg/);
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
  assert.deepEqual(result.wrappers, ['contents', 'contents', 'contents'], 'the ticket wrappers do not exist for phone layout');
  assert.ok(result.hidden.length >= 4 && result.hidden.every(display => display === 'none'), JSON.stringify(result.hidden));
  assert.equal(result.form, '0', 'the native phone rule still keeps the form at its natural height');
  assert.deepEqual(result.icons, ['none', 'none'], 'phone form actions keep their plain labels');
});

test('desktop output route figures explain destinations and fold away once casting', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await page.locator('#work-rail-tools').click();
  await page.evaluate(() => { for (const id of ['purek-settings', 'ear-monitor-host-settings']) document.getElementById(id).hidden = false; });
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const figures = await page.locator('.output-route-figure').evaluateAll(nodes => nodes.map(node => {
      const card = node.closest('.settings-section-card').getBoundingClientRect(), r = node.getBoundingClientRect();
      const probe = document.createElement('span'); probe.style.color = 'var(--accent-deep)'; node.appendChild(probe);
      const accent = getComputedStyle(probe).color; probe.remove();
      return {route: node.dataset.outputRoute, height: r.height, inside: r.left >= card.left && r.right <= card.right,
        color: getComputedStyle(node).color, accent, hidden: node.getAttribute('aria-hidden'),
        first: node === node.parentElement.firstElementChild};
    }));
    assert.deepEqual(figures.map(figure => figure.route), ['cast', 'guide-vocal']);
    for (const figure of figures) {
      assert.equal(figure.height, 124);
      assert.equal(figure.inside, true);
      assert.equal(figure.color, figure.accent, `${theme}: line art follows the theme accent`);
      assert.equal(figure.hidden, 'true');
      assert.equal(figure.first, true, 'the figure opens its card');
    }
  }
  await page.evaluate(() => { document.getElementById('purek-output').hidden = false; });
  assert.equal(await page.locator('[data-output-route="cast"]').evaluate(node => getComputedStyle(node).display), 'none');
  assert.equal(await page.locator('[data-output-route="guide-vocal"]').evaluate(node => getComputedStyle(node).display), 'grid');
  assert.equal(await page.locator('#ear-monitor-host-title').innerText(), await page.evaluate(() => t('earMonitor.hostTitle')));
});

test('phone-access headings and song detail actions carry small icons; compact cards do not',
  {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop', {theme: 'dark'});
    await page.locator('#remote-mini-trigger').click();
    const titles = await page.evaluate(() => [...document.querySelectorAll('#remote-mini-popover .remote-access-title')].map(node => {
      const before = getComputedStyle(node, '::before');
      return {mask: before.webkitMaskImage || before.maskImage, width: parseFloat(before.width), font: parseFloat(getComputedStyle(node).fontSize),
      color: before.backgroundColor, text: getComputedStyle(node).color};
    }));
    assert.equal(titles.length, 2);
    for (const title of titles) {
      assert.match(title.mask, /svg/);
      assert.ok(Math.abs(title.width - title.font * 1.125) < 0.5, 'icons scale with the heading text');
      assert.equal(title.color, title.text, 'the glyph takes the heading color');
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
  const status = await page.locator('#shared-search-message').evaluate(node => node.getBoundingClientRect().bottom);
  release();
  await page.locator('#shared-search-results .search-result-item').nth(3).waitFor();
  const cards = await page.evaluate(() => [...document.querySelectorAll('#shared-search-results .search-result-item')].map(card => {
    const r = card.getBoundingClientRect(); return [Math.round(r.left), Math.round(r.top), Math.round(r.width)];
  }));
  assert.deepEqual(outline.map(([left, top, width]) => [left, width]), cards.map(([left, top, width]) => [left, width]),
    'outlines use the result columns');
  // The searching status occupies its row above the grid only while waiting.
  assert.ok(outline[0][1] >= status && outline[0][1] - status <= 20, 'the outlines start directly below the status');
  assert.ok(outline[0][1] >= cards[0][1], 'results take the same place once the status row is gone');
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

test('desktop dual-screen console truncates a 24-character requester inside its column', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await fixture(page);
  await page.evaluate(() => {
    state.data.current_item = {...state.data.current_item, requester_name: 'M'.repeat(24)};
    state.presentationSession = {...state.presentationSession, mode: 'localDualScreen', phase: 'active'};
    applyPresentationCompositionDom(state.presentationSession.generation, 'stageOnly');
    renderCurrentPresentationScene(); renderPresentationHostSurface();
  });
  await page.locator('#work-rail-queue').click();
  const seen = new Set();
  for (const [width, height] of [[1440, 900], [1180, 800], [1024, 768], [900, 700]]) {
    await page.setViewportSize({width, height});
    const result = await page.evaluate(() => {
      const root = elements.presentationHostAnnouncement, now = root.querySelector('.presentation-host-now');
      const name = now.querySelector('.presentation-host-now-singer > span');
      const range = document.createRange(); range.selectNodeContents(name);
      const text = range.getBoundingClientRect(), shown = name.getBoundingClientRect(), panel = now.getBoundingClientRect();
      const list = root.querySelector('.presentation-host-next-song-overlay').getBoundingClientRect();
      return {display: getComputedStyle(now).display, panel: [panel.left, panel.right], shown: [shown.left, shown.right],
        textWider: text.width > shown.width, list: list.left, content: name.textContent};
    });
    if (result.display === 'none') continue;
    seen.add(width);
    assert.equal(result.content, 'M'.repeat(24));
    assert.ok(result.shown[0] >= result.panel[0] && result.shown[1] <= result.panel[1], `${width}: ${JSON.stringify(result)}`);
    assert.ok(result.shown[1] <= result.list + 0.5, `${width}: the name never reaches the following list`);
    assert.equal(result.textWider, true, 'the overflowing name is clipped with an ellipsis');
  }
  assert.ok(seen.size >= 2, 'the console was measured at several stage widths');
});
