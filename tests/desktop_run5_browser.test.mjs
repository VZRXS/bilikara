import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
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
const LANGUAGES = ['zh', 'en', 'ja'];

async function open(t, kind, {width = 1440, height = 900, reducedMotion = 'reduce', theme = 'light', init} = {}) {
  const client = CLIENTS[kind];
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Run5 界面 & '));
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
  if (init) await context.addInitScript(init.script, init.arg);
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.route('**/api/d1/category-browse*', route => route.fulfill({json: {ok: true, data: {
    items: [], has_more: false, offset: 0, limit: 20, next_offset: 0,
  }}}));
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

const frames = page => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));

// 07 · Discover categories ---------------------------------------------------

async function openCategories(page, kind) {
  if (kind === 'remote') {
    await page.locator('[data-remote-request-view="discover"]').click();
    await page.locator('[data-remote-discover-mode="categories"]').click();
    return '#remote-discover-categories-panel';
  }
  await page.locator('[data-host-workspace="request"]').click();
  await page.locator('#host-workspace-request').waitFor({state: 'visible'});
  await page.locator('[data-request-view="discover"]').click();
  await page.locator('[data-discover-mode="categories"]').click();
  return '#request-discover-categories';
}

async function strip(page, panel) {
  return page.locator(panel).evaluate(node => {
    const tabs = node.querySelector('[data-category-browser-tabs]');
    const active = tabs.querySelector('.category-browser-tab.active');
    const box = tabs.getBoundingClientRect(), own = active.getBoundingClientRect();
    const next = active.nextElementSibling?.matches('.category-browser-tab') ? active.nextElementSibling
      : active.previousElementSibling;
    const pair = next.getBoundingClientRect();
    const inside = rect => rect.left >= box.left - 1 && rect.right <= box.right + 1;
    return {id: active.dataset.categoryId, scroll: tabs.scrollLeft, max: tabs.scrollWidth - tabs.clientWidth,
      active: inside(own), neighbour: inside(pair), fits: Math.max(own.right, pair.right) - Math.min(own.left, pair.left) <= tabs.clientWidth,
      page: document.scrollingElement.scrollTop, owner: node.closest('.host-tool-panel, .request-panel, main')?.scrollTop ?? 0};
  });
}

for (const kind of ['desktop', 'remote']) {
  test(`07 ${kind} category strip brings the selected cover into view once`, {skip, timeout: 120000}, async t => {
    const size = kind === 'desktop' ? {width: 1440, height: 900} : {width: 390, height: 844};
    const {page} = await open(t, kind, size);
    const panel = await openCategories(page, kind);
    const before = await page.evaluate(() => document.scrollingElement.scrollTop);
    const target = await page.evaluate(() => categoryBrowseDefinitions()[20].id);
    await page.evaluate(id => loadCategoryBrowse({categoryId: id}), target);
    await page.locator(`${panel} .category-browser-tab.active`).waitFor();
    await frames(page);
    let view = await strip(page, panel);
    assert.equal(view.id, target);
    assert.ok(view.scroll > 0, `the strip left its first cover ${JSON.stringify(view)}`);
    assert.equal(view.active, true, `the selected cover is in view ${JSON.stringify(view)}`);
    if (view.fits) assert.equal(view.neighbour, true, `a readable neighbour is in view ${JSON.stringify(view)}`);
    assert.equal(view.page, before, 'only the strip scrolls');
    // The reader's own position survives later renders of the same category.
    await page.locator(`${panel} [data-category-browser-tabs]`).evaluate(tabs => { tabs.scrollLeft = 0; });
    await frames(page);
    await page.evaluate(() => renderCategoryBrowseView());
    await frames(page);
    assert.equal((await strip(page, panel)).scroll, 0, 'a refresh does not take the scroll back');
    // Switching to another category reveals it once.
    const last = await page.evaluate(() => categoryBrowseDefinitions().at(-1).id);
    await page.evaluate(id => loadCategoryBrowse({categoryId: id}), last);
    await page.locator(`${panel} .category-browser-tab.active[data-category-id="${last}"]`).waitFor();
    await frames(page);
    view = await strip(page, panel);
    assert.equal(view.active, true, `the switched cover is in view ${JSON.stringify(view)}`);
    assert.ok(Math.abs(view.scroll - view.max) <= 1, 'the last cover pairs with its previous neighbour at the end');
    if (view.fits) assert.equal(view.neighbour, true);
    // Leaving and entering again reveals it again.
    await page.evaluate(() => {
      state.categoryBrowseLevel = 'home';
      state.categoryBrowseSelectedId = '';
      renderCategoryBrowseView();
    });
    await page.evaluate(id => loadCategoryBrowse({categoryId: id}), target);
    await page.locator(`${panel} .category-browser-tab.active[data-category-id="${target}"]`).waitFor();
    await frames(page);
    assert.equal((await strip(page, panel)).active, true);
  });
}

test('07 desktop category switch animates only without reduced motion', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop', {reducedMotion: 'no-preference'});
  const panel = await openCategories(page, 'desktop');
  const [first, second] = await page.evaluate(() => [categoryBrowseDefinitions()[20].id, categoryBrowseDefinitions()[2].id]);
  await page.evaluate(id => loadCategoryBrowse({categoryId: id}), first);
  await page.locator(`${panel} .category-browser-tab.active`).waitFor();
  await frames(page);
  await page.evaluate(id => loadCategoryBrowse({categoryId: id}), second);
  await page.locator(`${panel} .category-browser-tab.active[data-category-id="${second}"]`).waitFor();
  await page.waitForFunction(selector => {
    const tabs = document.querySelector(selector + ' [data-category-browser-tabs]');
    const active = tabs.querySelector('.active').getBoundingClientRect(), box = tabs.getBoundingClientRect();
    return active.left >= box.left - 1 && active.right <= box.right + 1;
  }, panel, {timeout: 3000});
});

// The reveal's own motion yields to the reader and never forces its target:
// covered with and without scrollend (older engines lack it).
function withoutScrollend() {
  const add = EventTarget.prototype.addEventListener;
  EventTarget.prototype.addEventListener = function (type, ...rest) {
    return type === 'scrollend' ? undefined : add.call(this, type, ...rest);
  };
}
for (const [variant, init] of [['with scrollend', undefined], ['without scrollend', {script: withoutScrollend}]]) {
  test(`07 desktop category reveal yields to the reader ${variant}`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop', {reducedMotion: 'no-preference', init});
    const panel = await openCategories(page, 'desktop');
    const strip = `${panel} [data-category-browser-tabs]`;
    const ids = await page.evaluate(() => categoryBrowseDefinitions().map(category => category.id));
    const first = ids[0], last = ids.at(-1);
    const enter = async id => {
      await page.evaluate(id => loadCategoryBrowse({categoryId: id}), id);
      await page.locator(`${panel} .category-browser-tab.active[data-category-id="${id}"]`).waitFor();
      await page.waitForTimeout(1600);
    };
    // A same-category refresh during the reveal continues from where the
    // strip is, without jumping, and still finishes on the selected cover.
    await enter(first);
    const resumed = await page.evaluate(async ({strip, last}) => {
      const tabs = document.querySelector(strip);
      loadCategoryBrowse({categoryId: last});
      await new Promise(resolve => setTimeout(resolve, 90));
      const before = tabs.scrollLeft;
      renderCategoryBrowseView();
      const after = tabs.scrollLeft;
      await new Promise(resolve => setTimeout(resolve, 1600));
      const active = tabs.querySelector('.active').getBoundingClientRect(), box = tabs.getBoundingClientRect();
      return {before, after, final: tabs.scrollLeft, max: tabs.scrollWidth - tabs.clientWidth,
        visible: active.left >= box.left - 1 && active.right <= box.right + 1};
    }, {strip, last});
    assert.ok(resumed.before > 0 && resumed.before < resumed.max - 1, JSON.stringify(resumed));
    assert.ok(Math.abs(resumed.after - resumed.before) <= 1 && resumed.visible && Math.abs(resumed.final - resumed.max) <= 1,
      JSON.stringify(resumed));
    // A position written during the reveal is kept through later refreshes.
    await enter(first);
    const written = await page.evaluate(async ({strip, last}) => {
      const tabs = document.querySelector(strip);
      loadCategoryBrowse({categoryId: last});
      await new Promise(resolve => setTimeout(resolve, 90));
      tabs.scrollLeft = 37;
      renderCategoryBrowseView();
      const immediate = tabs.scrollLeft;
      await new Promise(resolve => setTimeout(resolve, 1600));
      renderCategoryBrowseView();
      return {immediate, final: tabs.scrollLeft};
    }, {strip, last});
    assert.deepEqual([Math.round(written.immediate), Math.round(written.final)], [37, 37], JSON.stringify(written));
    // The same write whose scroll event is handled before the refresh (still
    // inside the idle window) is recognised as an interruption too.
    await enter(first);
    const reported = await page.evaluate(async ({strip, last}) => {
      const tabs = document.querySelector(strip);
      loadCategoryBrowse({categoryId: last});
      // Wait until the reveal is well under way, so that 37 is a move back.
      while (tabs.scrollLeft < 300) await new Promise(resolve => requestAnimationFrame(resolve));
      const seen = new Promise(resolve => tabs.addEventListener('scroll', resolve, {once: true}));
      tabs.scrollLeft = 37;
      await seen;
      const eventLeft = tabs.scrollLeft;
      await new Promise(resolve => requestAnimationFrame(resolve));
      renderCategoryBrowseView();
      const refreshed = tabs.scrollLeft;
      await new Promise(resolve => setTimeout(resolve, 1600));
      return {event: eventLeft, refreshed, final: tabs.scrollLeft, max: tabs.scrollWidth - tabs.clientWidth};
    }, {strip, last});
    assert.equal(Math.round(reported.final), 37, 'a reverse move ends the reveal before the idle window ' + JSON.stringify(reported));
    // A wheel during the reveal hands the strip to the reader; a refresh keeps
    // where the reader stopped.
    await enter(first);
    const box = await page.locator(strip).boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.evaluate(last => loadCategoryBrowse({categoryId: last}), last);
    await page.waitForTimeout(90);
    await page.mouse.wheel(-400, 0);
    await page.waitForTimeout(900);
    const stop = await page.locator(strip).evaluate(tabs => ({left: tabs.scrollLeft, max: tabs.scrollWidth - tabs.clientWidth}));
    await page.evaluate(() => renderCategoryBrowseView());
    await frames(page);
    const kept = await page.locator(strip).evaluate(tabs => tabs.scrollLeft);
    assert.ok(stop.left < stop.max - 50 && Math.abs(kept - stop.left) <= 1, JSON.stringify({stop, kept}));
  });
}

// 09 · Pool weights and column heads -----------------------------------------

const OWNERS = Array.from({length: 11}, (_, i) => ({uid: String(300 + i), name: '音乐库 ' + (i + 1), count: 10 + i}));
const FOLDERS = Array.from({length: 12}, (_, i) => ({id: String(900 + i), title: '收藏夹 ' + (i + 1), uid: '42', count: 5 + i}));
async function openPool(page, kind) {
  await page.route('**/api/gatcha/pool-config*', route => route.request().method() === 'GET'
    ? route.fulfill({json: {ok: true, data: {scope: 'pool', uid_weight: 65, favlist_weight: 35,
      excluded_uids: ['300', '301'], excluded_favlist_folders: ['900', '901'],
      uid_options: OWNERS, favlist_folder_options: FOLDERS}}})
    : route.continue());
  if (kind === 'desktop') await page.locator('[data-host-workspace="random"]').click();
  if (kind === 'phone') {
    await page.locator('[data-android-page="request"]').click();
    await page.locator('#android-request-random').click();
  }
  await page.locator('#gatcha-pool-config-toggle').click();
  const dialog = page.locator(kind === 'remote' ? '#gatcha-pool-config-sheet' : '#gatcha-pool-config-modal');
  await dialog.waitFor({state: 'visible'});
  await page.waitForFunction(() => document.querySelectorAll('#gatcha-pool-uid-options input').length === 11);
  return dialog;
}

const poolGeometry = dialog => dialog.evaluate(node => {
  const box = el => { const r = el.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width}; };
  const scale = node.querySelector('#gatcha-pool-weight-label');
  const [uid, favlist] = [...scale.querySelectorAll('[data-pool-weight-side]')];
  const caption = scale.querySelector('.pool-weight-caption');
  const columns = [...node.querySelectorAll('#gatcha-pool-uid-options, #gatcha-pool-favlist-options')]
    .map(list => box(list.closest('.pool-config-column, .pool-config-section')));
  const heads = [...node.querySelectorAll('.pool-config-list-head h3')].map(h3 => {
    const count = h3.querySelector('.pool-config-count');
    return {text: count.textContent, hidden: count.hidden, height: h3.getBoundingClientRect().height,
      inline: count.getBoundingClientRect().top >= h3.getBoundingClientRect().top - 1
        && count.getBoundingClientRect().bottom <= h3.getBoundingClientRect().top + 25,
      overlap: (() => { const a = h3.getBoundingClientRect(), b = h3.parentElement.querySelector('.pool-config-bulk-actions').getBoundingClientRect();
        return a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom; })()};
  });
  const slider = node.querySelector('#gatcha-pool-weight-slider');
  const hit = (a, b) => a.right > b.left && a.left < b.right && a.bottom > b.top && a.top < b.bottom;
  return {sides: [uid.textContent.trim(), favlist.textContent.trim()], uid: box(uid), favlist: box(favlist),
    caption: box(caption), scale: box(scale), slider: box(slider), columns, heads,
    valueText: slider.getAttribute('aria-valuetext'), value: slider.value,
    overflow: scale.scrollWidth > scale.clientWidth + 1,
    clash: hit(box(uid), box(caption)) || hit(box(favlist), box(caption)) || hit(box(uid), box(favlist)),
    swatches: [...scale.querySelectorAll('.pool-weight-swatch')].map(el => getComputedStyle(el).backgroundColor)};
});

test('09 desktop pool weights sit over their own columns with counts in the heads', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  const dialog = await openPool(page, 'desktop');
  for (const [width, height] of [[1440, 900], [900, 700], [700, 600]]) {
    await page.setViewportSize({width, height});
    for (const theme of THEMES) {
      await page.evaluate(theme => applyTheme(theme), theme);
      await frames(page);
      const g = await poolGeometry(dialog);
      const detail = JSON.stringify({width, theme, ...g});
      assert.deepEqual(g.sides, ['UID 65%', '收藏夹 35%'], detail);
      assert.equal(g.valueText, 'UID 65% | 收藏夹 35%', detail);
      assert.equal(g.overflow || g.clash, false, detail);
      assert.ok(g.uid.left >= g.slider.left - 1 && Math.abs(g.uid.left - g.slider.left) <= 1, detail);
      assert.ok(Math.abs(g.favlist.right - g.slider.right) <= 1, detail);
      assert.ok(g.scale.bottom <= g.slider.top + 0.5, detail);
      if (g.columns[0].top === g.columns[1].top) {
        // Two columns: each end of the scale stands over its own column.
        assert.ok(Math.abs(g.uid.left - g.columns[0].left) <= 2, detail);
        assert.ok(Math.abs(g.favlist.right - g.columns[1].right) <= 6, detail);
      }
      assert.ok(g.swatches.every(color => color !== 'rgba(0, 0, 0, 0)'), detail);
      assert.notEqual(g.swatches[0], g.swatches[1], detail);
      assert.deepEqual(g.heads.map(h => [h.text, h.hidden]), [['已选 9 / 11', false], ['已选 10 / 12', false]], detail);
      for (const head of g.heads) assert.ok(head.inline && !head.overlap && head.height <= 25, detail);
    }
  }
  // Counts and sides follow the draft as it changes.
  await page.locator('#gatcha-pool-uid-options input').nth(2).uncheck();
  await page.locator('#gatcha-pool-favlist-select-all').click();
  let g = await poolGeometry(dialog);
  assert.deepEqual(g.heads.map(h => h.text), ['已选 8 / 11', '已选 12 / 12']);
  await page.locator('#gatcha-pool-uid-select-none').click();
  await page.locator('#gatcha-pool-weight-slider').evaluate(slider => {
    slider.value = '30';
    slider.dispatchEvent(new Event('input', {bubbles: true}));
  });
  g = await poolGeometry(dialog);
  assert.deepEqual([g.sides, g.heads.map(h => h.text), g.valueText],
    [['UID 30%', '收藏夹 70%'], ['已选 0 / 11', '已选 12 / 12'], 'UID 30% | 收藏夹 70%']);
  for (const [language, sides, count] of [['en', ['UID 30%', 'Favorites 70%'], 'Selected 0 / 11'], ['ja', ['UID 30%', 'お気に入り 70%'], '選択 0 / 11']]) {
    await page.evaluate(language => setLanguage(language), language);
    g = await poolGeometry(dialog);
    assert.deepEqual([g.sides, g.heads[0].text], [sides, count], language);
    assert.equal(g.overflow || g.clash, false, language);
  }
});

for (const kind of ['phone', 'remote']) {
  test(`09 ${kind} pool weights and counts fit narrow sheets in every language`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, kind, {width: 360, height: 760});
    const dialog = await openPool(page, kind);
    for (const width of [360, 390, 412]) {
      await page.setViewportSize({width, height: 800});
      for (const language of LANGUAGES) {
        await page.evaluate(language => setLanguage(language), language);
        await frames(page);
        const g = await poolGeometry(dialog);
        const detail = JSON.stringify({kind, width, language, ...g});
        assert.equal(g.overflow || g.clash, false, detail);
        assert.ok(g.uid.left >= g.slider.left - 1 && g.favlist.right <= g.slider.right + 1, detail);
        assert.ok(g.uid.left < g.favlist.left, detail);
        assert.ok(g.heads.every(head => !head.hidden && head.inline && !head.overlap), detail);
        assert.ok(g.scale.right <= width && g.scale.left >= 0, detail);
      }
    }
  });
}
