// Rendered checks for the adopted desktop UI run-5 items on the real native Host
// (desktop) and the native alpha (Android phone Host and LAN Remote): the
// category strip keeps the selected cover in view (07), the pool weights sit on
// their own sides with selection counts in the column heads (09), the
// audience-screen map (13) and the settings finder (14).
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
  await page.locator(kind === 'phone' ? '[data-android-page="request"]' : '[data-host-workspace="request"]').click();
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

// While a song plays the Host renders a snapshot every second, often between
// the press and the release of a click.
test('07 desktop a snapshot during a press keeps the click, hover and keyboard focus on browse controls', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, 'desktop');
  const panel = await openCategories(page, 'desktop');
  const press = async (selector, name) => {
    const box = await page.locator(selector).first().boundingBox();
    await page.locator(selector).first().evaluate(node => { window.pressed = node; });
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2); await page.mouse.down();
    await page.evaluate(() => { state.data = {...state.data, updated_at: Date.now()}; render(); });
    assert.equal(await page.evaluate(() => pressed.isConnected && pressed.matches(':hover')), true, `${name} keeps its node`);
    await page.mouse.up();
  };
  await press(`${panel} .category-browser-card:nth-child(2)`, 'category card');
  await page.waitForFunction(() => state.categoryBrowseLevel === 'detail' && !state.categoryBrowseLoading);
  const third = await page.evaluate(() => categoryBrowseDefinitions()[2].id);
  await press(`${panel} .category-browser-tab[data-category-id="${third}"]`, 'category strip');
  await page.waitForFunction(id => state.categoryBrowseSelectedId === id && !state.categoryBrowseLoading, third);
  assert.deepEqual(await page.locator(`${panel} .category-browser-tab.active`).evaluateAll(nodes => nodes.map(node => [node.dataset.categoryId, node.disabled])),
    [[third, false]], 'the mark follows the choice in place');

  let requested = [];
  await page.route('**/api/d1/browse*', route => { requested.push(new URL(route.request().url()).search); return route.fulfill({json: {ok: true, data: {
    tags: [{tag: 'Aimer', locale: 'ja', count: 7}, {tag: 'Ado', locale: 'ja', count: 10}], items: [], has_more: false, next_offset: 0}}}); });
  await page.locator('[data-discover-mode="name"]').click();
  await press('.tag-letter-button[data-letter="A"]', 'letter');
  await page.locator('.tag-browser-tag[data-tag="Ado"]').waitFor();
  await page.locator('.tag-letter-button[data-letter="B"]').focus();
  await page.evaluate(() => render());
  assert.equal(await page.evaluate(() => document.activeElement?.dataset.letter), 'B', 'focus stays on the letter');
  const before = requested.length;
  await press('.tag-browser-tag[data-tag="Ado"]', 'name tag');
  await page.waitForFunction(() => state.d1BrowseLevel === 'items' && !state.d1BrowseLoading);
  assert.ok(requested.length > before, 'the pressed name opens');
  await page.evaluate(() => { setLanguage('en'); });
  await page.locator('[data-d1-browse-back], .tag-browser-back').filter({visible: true}).first().click();
  assert.match(await page.locator('.tag-browser-tag[data-tag="Ado"]').innerText(), /10 songs/, 'a language change still redraws the list');
});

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

for (const [kind, width] of [['desktop', 1440], ['desktop', 1024], ['remote', 390], ['phone', 360]]) {
  test(`07 ${kind} ${width} keeps Back beside the strip and category names whole`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, kind, {width, height: kind === 'desktop' ? 900 : 780});
    const panel = await openCategories(page, kind);
    for (const [theme, language] of THEMES.map((theme, index) => [theme, LANGUAGES[(index + 1) % 3]])) {
      await page.evaluate(([theme, language]) => { applyTheme(theme); setLanguage(language); }, [theme, language]);
      const ids = await page.evaluate(() => categoryBrowseDefinitions().map(category => category.id));
      for (const id of [ids[0], ids[20], ids.at(-1)]) {
        await page.evaluate(id => loadCategoryBrowse({categoryId: id}), id);
        await page.locator(`${panel} .category-browser-tab.active[data-category-id="${id}"]`).waitFor();
        await frames(page);
        const view = await page.locator(panel).evaluate(node => {
          const back = node.querySelector('[data-category-browse-back]'), box = back.getBoundingClientRect();
          const bar = back.closest('.browse-search-bar').getBoundingClientRect();
          const search = back.closest('.browse-search-bar').querySelector('.browse-search-cancel').getBoundingClientRect();
          const hit = x => document.elementFromPoint(x, box.top + box.height / 2) === back;
          const strip = node.querySelector('[data-category-browser-tabs]').getBoundingClientRect();
          const names = [...node.querySelectorAll('.category-browser-tab-name')].filter(name => {
            const range = document.createRange(), cover = name.parentElement.getBoundingClientRect();
            range.selectNodeContents(name);
            const text = range.getBoundingClientRect();
            return name.scrollWidth > name.clientWidth + 1 || text.left < cover.left + 2 || text.right > cover.right - 2
              || text.top < cover.top || text.bottom > cover.bottom;
          }).map(name => name.textContent);
          return {text: back.textContent, shape: [box.width, box.height, getComputedStyle(back).borderTopLeftRadius], left: box.left - bar.left, hit: hit(box.left + 3) && hit(box.right - 3),
            beside: strip.left - box.right, center: box.top + box.height / 2 - search.top - search.height / 2, names};
        });
        assert.equal(view.text, await page.evaluate(() => t('common.back')));
        assert.deepEqual(view.shape, [44, 44, '50%'], 'one level up is a round chevron');
        assert.ok(Math.abs(view.left) <= 1 && view.hit && view.beside >= 0 && Math.abs(view.center) <= 1,
          JSON.stringify({kind, theme, language, id, ...view}));
        assert.deepEqual(view.names, [], `${kind} ${theme} ${language} category names stay whole`);
      }
      if (kind === 'desktop') continue; // white names on the covers themselves
      // The Remote's title pill stays readable on the brightest possible artwork.
      const colors = await page.addStyleTag({content: `.category-browser-tab-media{background:#fff!important}
        .category-browser-tab-media img{visibility:hidden!important}.probe-label{color:transparent!important;text-shadow:none!important}`});
      for (const target of ['.category-browser-tab.active', '.category-browser-tab:not(.active)']) {
        const label = page.locator(`${panel} ${target} .category-browser-tab-name`).last();
        await label.scrollIntoViewIfNeeded();
        const probe = await label.evaluate(name => {
          const range = document.createRange(), color = getComputedStyle(name).color;
          range.selectNodeContents(name);
          const {x, y, width, height} = range.getBoundingClientRect();
          name.classList.add('probe-label');
          return {color, clip: {x: x + 2, y: y + 2, width: Math.max(4, Math.min(width, innerWidth - x) - 4), height: height - 4}};
        });
        await frames(page);
        const shot = (await page.screenshot({clip: probe.clip})).toString('base64');
        const contrast = await page.evaluate(async ({shot, color}) => {
          const image = await createImageBitmap(new Blob([Uint8Array.from(atob(shot), value => value.charCodeAt(0))]));
          const context = new OffscreenCanvas(image.width, image.height).getContext('2d');
          context.drawImage(image, 0, 0);
          const light = rgb => rgb.slice(0, 3).map(value => value / 255)
            .map(value => value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4)
            .reduce((sum, value, index) => sum + value * [.2126, .7152, .0722][index], 0);
          const text = light(color.match(/[\d.]+/g).map(Number));
          let least = 21;
          for (let y = 0; y < image.height; y++) {
            const own = light([...context.getImageData(Math.floor(image.width / 2), y, 1, 1).data]);
            least = Math.min(least, (Math.max(text, own) + .05) / (Math.min(text, own) + .05));
          }
          return least;
        }, {shot, color: probe.color});
        assert.ok(contrast >= 4.5, `${kind} ${theme} ${target} label contrast ${contrast.toFixed(2)}`);
        await label.evaluate(name => name.classList.remove('probe-label'));
      }
      await colors.evaluate(node => node.remove());
    }
  });
}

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
    for (const width of [320, 360, 390, 412]) {
      await page.setViewportSize({width, height: 800});
      for (const language of LANGUAGES) {
        await page.evaluate(language => setLanguage(language), language);
        await frames(page);
        const g = await poolGeometry(dialog);
        const detail = JSON.stringify({kind, width, language, ...g});
        assert.equal(g.overflow || g.clash, false, detail);
        // Each share stands at its end of the slider; the tabs only name the lists.
        assert.ok(g.uid.width > 0 && Math.abs(g.uid.left - g.slider.left) <= 1 && g.favlist.width > 0 && Math.abs(g.favlist.right - g.slider.right) <= 1, detail);
        assert.ok(g.sides.every(side => /\d+%$/.test(side)), detail);
        const tabs = dialog.locator('.pool-config-sides [role="tab"]');
        assert.deepEqual(await tabs.allTextContents(), ['UID', {zh: '收藏夹', en: 'Favorites', ja: 'お気に入り'}[language]], detail);
        for (const [index, tab] of (await tabs.all()).entries()) {
          await tab.click();
          const shown = await poolGeometry(dialog);
          assert.deepEqual(shown.columns.map(column => column.width > 0), [index === 0, index === 1], detail);
          const head = shown.heads[index];
          assert.ok(!head.hidden && head.inline && !head.overlap && head.height > 0, detail);
        }
        await tabs.first().click();
        assert.ok(g.scale.right <= width && g.scale.left >= 0, detail);
      }
    }
  });
}

// 13 · Audience-screen map ---------------------------------------------------

const DISPLAYS = [
  {id: 'laptop', name: '内置显示器', positionX: 0, positionY: 0, width: 1920, height: 1080, scaleFactor: 1, builtIn: true,
    controller: true, selectable: true, identityStable: true, identityQuality: 'stable'},
  {id: 'tv', name: '客厅电视', positionX: 1920, positionY: -540, width: 3840, height: 2160, scaleFactor: 1,
    selectable: true, identityStable: true, identityQuality: 'stable'},
  {id: 'tall', name: '竖屏显示器', positionX: -1080, positionY: -420, width: 1080, height: 1920, scaleFactor: 1,
    selectable: true, identityStable: true, identityQuality: 'stable'},
];
function presentationStub(displays) {
  window.presentationCalls = [];
  const session = {mode: 'singleScreen', phase: 'inactive', generation: 0, controllerReady: false, hostReady: false,
    selectedOutputDisplayId: '', controllerDisplayId: 'laptop', playbackAuthority: 'host', mediaRendererOwner: 'host'};
  window.BilikaraNativePresentation = {platform: 'windows',
    invoke: async command => {
      window.presentationCalls.push(command);
      if (command === 'get_presentation_session') return {...session};
      if (command === 'get_presentation_displays') return {monitorCount: displays.length, controllerDisplayId: 'laptop',
        recommendedDisplayId: 'tv', displays};
      return null;
    },
    listen: async () => () => {},
    postMaster() {},
  };
  window.__TAURI__ = {};
}

async function openDisplays(page) {
  await page.waitForFunction(() => state.presentationDisplayInfo?.displays?.length);
  await page.locator('#presentation-settings-toggle').click();
  // The screens are folded away once one is chosen.
  const choose = page.locator('#presentation-choose-button');
  if (await choose.getAttribute('aria-expanded') !== 'true') await choose.click();
  await page.locator('#presentation-display-list button').first().waitFor({state: 'visible'});
  await frames(page);
}

const mapState = page => page.evaluate(() => {
  const map = document.getElementById('presentation-display-map');
  const list = document.getElementById('presentation-display-list');
  const screens = [...map.querySelectorAll('.presentation-display-screen')].map(screen => {
    const r = screen.getBoundingClientRect(), glass = screen.querySelector('.presentation-display-glass');
    const after = getComputedStyle(glass, '::after');
    return {id: screen.dataset.displayMapId, x: r.left, y: r.top, w: r.width, h: r.height,
      target: screen.classList.contains('is-target'), host: screen.classList.contains('is-host'),
      underline: after.content !== 'none' && after.height === '3px', border: getComputedStyle(glass).borderTopColor,
      borderWidth: getComputedStyle(glass).borderTopWidth, number: screen.querySelector('.presentation-display-index')?.textContent};
  });
  const green = (() => { const probe = document.createElement('span'); probe.style.color = 'var(--green)'; map.append(probe);
    const color = getComputedStyle(probe).color; probe.remove(); return color; })();
  return {hidden: map.hidden, compact: map.classList.contains('is-compact'), screens, green, mapBottom: map.getBoundingClientRect().bottom, listTop: list.getBoundingClientRect().top,
    rows: list.querySelectorAll('button[data-presentation-display-id]').length,
    inline: list.querySelectorAll('.presentation-display-plan').length,
    focusable: map.querySelectorAll('button, a, input, [tabindex]').length, ariaHidden: map.getAttribute('aria-hidden'),
    pointer: getComputedStyle(map).pointerEvents, calls: window.presentationCalls,
    within: map.getBoundingClientRect().right <= innerWidth && map.scrollWidth <= map.clientWidth + 1};
});

// Each cell keeps its 14px number inside the border and clear of the Host underline.
const cellLayout = page => page.evaluate(() => [...document.querySelectorAll('#presentation-display-map .presentation-display-screen')].map(screen => {
  const glass = screen.querySelector('.presentation-display-glass'), number = screen.querySelector('.presentation-display-index');
  const g = glass.getBoundingClientRect(), n = number.getBoundingClientRect(), style = getComputedStyle(glass), after = getComputedStyle(glass, '::after');
  const inner = {top: g.top + parseFloat(style.borderTopWidth), bottom: g.bottom - parseFloat(style.borderBottomWidth)};
  const host = screen.classList.contains('is-host');
  const lineBottom = inner.bottom - parseFloat(after.bottom || '0'), lineTop = lineBottom - parseFloat(after.height || '0');
  return {id: screen.dataset.displayMapId, font: getComputedStyle(number).fontSize, host,
    inside: n.top >= inner.top - 0.5 && n.bottom <= inner.bottom + 0.5,
    clear: !host || (n.bottom <= lineTop + 0.5 && lineBottom <= inner.bottom + 0.5)};
}));
const assertCells = (cells, detail) => {
  assert.ok(cells.length > 0, detail);
  for (const cell of cells) assert.deepEqual([cell.font, cell.inside, cell.clear], ['14px', true, true], detail + ' ' + JSON.stringify(cell));
};

test('13 desktop audience-screen map follows reported placement in every theme', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop', {init: {script: presentationStub, arg: DISPLAYS}});
  await openDisplays(page);
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await frames(page);
    const m = await mapState(page);
    const detail = JSON.stringify({theme, ...m});
    assert.equal(m.hidden, false, detail);
    assert.equal(m.screens.length, 3, detail);
    assert.ok(m.mapBottom <= m.listTop + 0.5, 'the map stands above the list');
    assert.equal(m.rows, 3);
    const by = Object.fromEntries(m.screens.map(screen => [screen.id, screen]));
    // Left-to-right and vertical placement keep the system's arrangement.
    assert.ok(by.tall.x < by.laptop.x && by.laptop.x < by.tv.x, detail);
    assert.ok(by.tv.y < by.laptop.y && by.tall.y < by.laptop.y, detail);
    assert.ok(Math.abs(by.tv.w / by.laptop.w - 2) < 0.06 && by.tall.h > by.tall.w, detail);
    assert.deepEqual(m.screens.filter(s => s.host).map(s => [s.id, s.underline]), [['laptop', true]], detail);
    assert.deepEqual(m.screens.filter(s => s.target).map(s => s.id), ['tv'], detail);
    assert.equal(by.tv.border, m.green, detail);
    assert.equal(by.tv.borderWidth, '2px', detail);
    assert.notEqual(by.laptop.border, m.green, detail);
    assert.deepEqual([m.focusable, m.ariaHidden, m.pointer, m.within], [3, null, 'auto', true], detail);
    assertCells(await cellLayout(page), detail);
  }
  const cell = page.locator('[data-display-map-id="tall"]');
  await cell.click();
  assert.equal(await cell.getAttribute('aria-pressed'), 'true');
  assert.equal(await cell.evaluate(n => document.activeElement === n), true);
  assert.equal(await page.locator('#presentation-display-list [aria-pressed=true]').getAttribute('data-presentation-display-id'), 'tall');
  await page.locator('[data-display-map-id="tv"]').press('Space');
  assert.equal(await page.locator('#presentation-display-list [aria-pressed=true]').getAttribute('data-presentation-display-id'), 'tv');
  // The list still chooses; the map follows it.
  await page.locator('#presentation-display-list button[data-presentation-display-id="tall"]').click();
  await frames(page);
  let m = await mapState(page);
  assert.deepEqual(m.screens.filter(s => s.target).map(s => s.id), ['tall']);
  // Choosing the Host's own screen in a short window keeps one smaller map
  // with the same arrangement, Host mark and target colour, and both lists
  // stay reachable.
  for (const theme of THEMES) for (const [width, height] of [[900, 700], [700, 600]]) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await page.setViewportSize({width, height});
    await page.locator('#presentation-display-list button[data-presentation-display-id="laptop"]').click();
    await frames(page);
    m = await mapState(page);
    const detail = JSON.stringify({theme, width, height, ...m});
    assertCells(await cellLayout(page), detail);
    assert.deepEqual([m.hidden, m.compact, m.inline, m.screens.length], [false, true, 0, 3], detail);
    const by = Object.fromEntries(m.screens.map(screen => [screen.id, screen]));
    assert.ok(by.tall.x < by.laptop.x && by.laptop.x < by.tv.x && by.tv.y < by.laptop.y, detail);
    assert.deepEqual(m.screens.filter(s => s.host).map(s => [s.id, s.underline]), [['laptop', true]], detail);
    assert.deepEqual(m.screens.filter(s => s.target).map(s => [s.id, s.border, s.borderWidth]), [['laptop', m.green, '2px']], detail);
    assert.ok(m.mapBottom <= m.listTop + 0.5, detail);
    const reach = await page.evaluate(() => [...document.querySelectorAll(
      '#presentation-display-list button[data-presentation-display-id], #presentation-host-display-list button')].map(button => {
      button.scrollIntoView({block: 'nearest'});
      const r = button.getBoundingClientRect();
      return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)?.closest('button') === button;
    }));
    assert.ok(reach.length === 5 && reach.every(Boolean), JSON.stringify({width, reach}));
  }
  assert.ok(!m.calls.includes('show_presentation_display_identifiers'), 'the map never opens identifier windows');
});

test('13 compact map keeps room for numbers and the Host underline with stacked screens', {skip, timeout: 120000}, async t => {
  const stacked = [{...DISPLAYS[0], positionX: 0, positionY: 0}, {...DISPLAYS[1], positionX: 0, positionY: 1080}];
  const {page} = await open(t, 'desktop', {width: 900, height: 700, init: {script: presentationStub, arg: stacked}});
  await openDisplays(page);
  for (const theme of THEMES) for (const [width, height] of [[900, 700], [700, 600]]) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await page.setViewportSize({width, height});
    await page.locator('#presentation-display-list button[data-presentation-display-id="laptop"]').click();
    await frames(page);
    const m = await mapState(page);
    const detail = JSON.stringify({theme, width, height, ...m});
    assert.deepEqual([m.hidden, m.compact, m.screens.length], [false, true, 2], detail);
    const by = Object.fromEntries(m.screens.map(screen => [screen.id, screen]));
    assert.ok(by.laptop.y < by.tv.y && Math.abs(by.laptop.x - by.tv.x) < 1 && by.laptop.h >= 29.5, detail);
    assert.deepEqual(m.screens.filter(s => s.target).map(s => [s.id, s.border, s.borderWidth]), [['laptop', m.green, '2px']], detail);
    assertCells(await cellLayout(page), detail);
    const reach = await page.evaluate(() => [...document.querySelectorAll(
      '#presentation-display-list button[data-presentation-display-id], #presentation-host-display-list button')].map(button => {
      button.scrollIntoView({block: 'nearest'});
      const r = button.getBoundingClientRect();
      return document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)?.closest('button') === button;
    }));
    assert.ok(reach.length === 3 && reach.every(Boolean), JSON.stringify({theme, width, reach}));
  }
});

test('13 keyboard selection keeps focus on the chosen row when the Host is not listed first', {skip, timeout: 120000}, async t => {
  const ordered = [DISPLAYS[1], DISPLAYS[0], DISPLAYS[2]];
  const {page} = await open(t, 'desktop', {width: 900, height: 700, init: {script: presentationStub, arg: ordered}});
  await openDisplays(page);
  for (const id of ['laptop', 'tall', 'tv']) {
    await page.locator(`#presentation-display-list button[data-presentation-display-id="${id}"]`).focus();
    await page.keyboard.press('Enter');
    await frames(page);
    const focus = await page.evaluate(() => ({tag: document.activeElement.tagName,
      id: document.activeElement.dataset.presentationDisplayId, inList: document.getElementById('presentation-display-list').contains(document.activeElement),
      target: [...document.querySelectorAll('#presentation-display-map .is-target')].map(node => node.dataset.displayMapId)}));
    assert.deepEqual(focus, {tag: 'BUTTON', id, inList: true, target: [id]}, id);
  }
});

test('13 unrelated Host renders neither measure nor rebuild the map', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop', {init: {script: presentationStub, arg: DISPLAYS}});
  await openDisplays(page);
  const result = await page.evaluate(() => {
    const list = document.getElementById('presentation-display-list'), map = document.getElementById('presentation-display-map');
    const plan = map.firstElementChild;
    let reads = 0;
    const own = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth');
    Object.defineProperty(list, 'clientWidth', {configurable: true, get() { reads += 1; return own.get.call(this); }});
    for (let i = 0; i < 3; i += 1) render();
    renderPresentationOutputControl();
    delete list.clientWidth;
    return {reads, same: map.firstElementChild === plan, hidden: map.hidden};
  });
  assert.deepEqual(result, {reads: 0, same: true, hidden: false});
});

const omit = (display, key) => { const copy = {...display}; delete copy[key]; return copy; };
for (const [name, displays] of [
  ['without positions', DISPLAYS.map(({positionX, positionY, ...display}) => display)],
  ['with one missing axis', [omit(DISPLAYS[0], 'positionX'), {...DISPLAYS[1], positionY: 0}]],
  ['with a null axis', [DISPLAYS[0], {...DISPLAYS[1], positionY: null}, DISPLAYS[2]]],
  ['without a size', [DISPLAYS[0], DISPLAYS[1], omit(DISPLAYS[2], 'width')]],
  ['while mirrored', DISPLAYS.map((display, index) => index === 1 ? {...display, mirrored: true, selectable: false} : display)],
]) {
  test(`13 desktop display list falls back ${name}`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, 'desktop', {init: {script: presentationStub, arg: displays}});
    await openDisplays(page);
    let m = await mapState(page);
    assert.deepEqual([m.hidden, m.inline, m.rows], [true, 0, displays.length], JSON.stringify(m));
    // The short-window Host choice falls back the same way.
    await page.setViewportSize({width: 900, height: 700});
    await page.locator('#presentation-display-list button[data-presentation-display-id="laptop"]').click();
    await frames(page);
    m = await mapState(page);
    assert.deepEqual([m.hidden, m.inline, m.screens.length], [true, 0, 0], JSON.stringify(m));
    assert.ok(!m.calls.includes('show_presentation_display_identifiers'));
  });
}

test('13 desktop map accepts a reported origin of zero', {skip, timeout: 120000}, async t => {
  const pair = [{...DISPLAYS[0], positionX: 0, positionY: 0}, {...DISPLAYS[1], positionX: 1920, positionY: 0, width: 1920, height: 1080}];
  const {page} = await open(t, 'desktop', {init: {script: presentationStub, arg: pair}});
  await openDisplays(page);
  const m = await mapState(page);
  const by = Object.fromEntries(m.screens.map(screen => [screen.id, screen]));
  assert.equal(m.hidden, false, JSON.stringify(m));
  assert.ok(by.laptop.x < by.tv.x && Math.abs(by.laptop.y - by.tv.y) < 1 && Math.abs(by.laptop.w - by.tv.w) < 1, JSON.stringify(m));
  await page.locator('[data-display-map-id="tv"]').focus();
  const focused = await page.evaluate(() => {
    // A geometry refresh can report mirrored screens while the menu is open.
    renderPresentationDisplayMap(state.presentationDisplayInfo.displays.map(display => ({...display, positionX: 0})));
    return document.activeElement.dataset.presentationDisplayId;
  });
  assert.equal(focused, 'tv', 'focus transfers to the corresponding row when the map disappears');
});

// 14 · Settings finder -------------------------------------------------------

async function openSettings(page) {
  await page.locator('[data-host-workspace="settings"]').click();
  await page.locator('#host-workspace-settings').waitFor({state: 'visible'});
  await frames(page);
}

const finder = page => page.evaluate(() => {
  const head = document.querySelector('#host-workspace-settings .settings-workspace-head');
  const trigger = document.getElementById('settings-find-trigger');
  const panel = document.getElementById('settings-find-panel');
  const title = head.querySelector('h2').getBoundingClientRect(), button = trigger.getBoundingClientRect();
  const rect = panel.getBoundingClientRect();
  return {hidden: panel.hidden, expanded: trigger.getAttribute('aria-expanded'), active: document.activeElement?.id || document.activeElement?.className,
    results: [...panel.querySelectorAll('.settings-find-result')].map(node => ({
      title: node.querySelector('.settings-find-result-title').textContent, meta: node.querySelector('.settings-find-result-meta')?.textContent || ''})),
    empty: panel.querySelector('.settings-find-empty')?.textContent || '',
    groups: [...document.querySelectorAll('#host-workspace-settings .settings-workspace-body > .settings-section')]
      .filter(section => !section.hidden && section.getClientRects().length).map(section => section.querySelector('h3').textContent.trim()),
    beside: button.left >= title.right && button.top < title.bottom && button.bottom > title.top - 24,
    height: button.height, panel: {left: rect.left, right: rect.right, bottom: rect.bottom},
    rects: {title: [title.left, title.top, title.right, title.bottom], button: [button.left, button.top, button.right, button.bottom]},
    animation: getComputedStyle(panel).animationName, viewport: innerWidth};
});

test('14 desktop settings finder locates fields from the header in every language', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop');
  await openSettings(page);
  for (const [width, height] of [[1440, 900], [900, 700], [700, 600]]) {
    await page.setViewportSize({width, height});
    for (const language of LANGUAGES) {
      await page.evaluate(language => setLanguage(language), language);
      await page.locator('#settings-find-trigger').click();
      let f = await finder(page);
      const detail = JSON.stringify({width, language, ...f});
      assert.deepEqual([f.hidden, f.expanded, f.active], [false, 'true', 'settings-find-input'], detail);
      assert.ok(f.beside && f.height === 44, detail);
      assert.deepEqual(f.results.map(r => r.title), f.groups, 'groups come first');
      assert.ok(f.groups.length >= 4, detail);
      assert.ok(f.panel.left >= 0 && f.panel.right <= f.viewport, detail);
      assert.equal(f.animation, 'none', 'reduced motion opens without animation');
      const [label, group] = await page.evaluate(() => [t('service.diagnostics'), t('service.advancedSettings')]);
      await page.locator('#settings-find-input').fill(label.slice(0, 2));
      f = await finder(page);
      assert.ok(f.results.some(r => r.title === label && r.meta === group), JSON.stringify({width, language, f}));
      await page.locator('#settings-find-input').fill(label);
      await page.locator('#settings-find-input').press('Enter');
      await frames(page);
      const located = await page.evaluate(label => {
        const node = [...document.querySelectorAll('#host-workspace-settings .cache-panel-label')].find(n => n.textContent.trim() === label);
        const row = node.closest('.cache-panel-row'), body = document.querySelector('#host-workspace-settings .settings-workspace-body');
        const r = row.getBoundingClientRect(), b = body.getBoundingClientRect(), focused = document.activeElement;
        return {marked: row.classList.contains('is-find-target'), inside: r.top >= b.top - 1 && r.bottom <= b.bottom + 1,
          focusInRow: row.contains(focused) && focused !== node, help: Boolean(focused.closest('.cache-advanced-info')),
          control: focused.matches('button, input, select')};
      }, label);
      assert.deepEqual(located, {marked: true, inside: true, focusInRow: true, help: false, control: true}, JSON.stringify({width, language, located}));
      f = await finder(page);
      assert.deepEqual([f.hidden, f.expanded], [true, 'false']);
      // Rows with several settings focus the matched label's own control.
      for (const [key, id] of [
        ['settings.requesterDisplayLabel', 'requester-display-style'],
        ['settings.requesterMulticolorLabel', 'requester-multicolor'],
        ['settings.playbackAmbience', 'playback-ambience-checkbox'],
        ['service.resetOffset', 'reset-offset-checkbox'],
        ['service.copyDiagnosticsMarkdown', 'diagnostic-copy-button'],
        ['network.title', 'network-diagnostics-toggle'],
        ['cast.downloadPacing.label', 'cast-download-pacing-toggle'],
      ]) {
        const text = await page.evaluate(key => t(key), key);
        await page.locator('#settings-find-trigger').click();
        await page.locator('#settings-find-input').fill(text);
        await page.locator('#settings-find-input').press('Enter');
        await frames(page);
        assert.equal(await page.evaluate(() => document.activeElement.id), id, JSON.stringify({width, language, text}));
      }
    }
  }
  // Keyboard: arrows move through results; a group result focuses its heading; Escape returns.
  await page.setViewportSize({width: 1440, height: 900});
  await page.evaluate(() => setLanguage('zh'));
  await page.locator('#settings-find-trigger').click();
  await page.locator('#settings-find-input').press('ArrowDown');
  assert.equal(await page.evaluate(() => document.activeElement.classList.contains('settings-find-result')), true);
  await page.keyboard.press('ArrowUp');
  assert.equal(await page.evaluate(() => document.activeElement.id), 'settings-find-input');
  await page.locator('#settings-find-input').fill('播放与下载');
  await page.locator('#settings-find-input').press('Enter');
  await frames(page);
  assert.equal(await page.evaluate(() => document.activeElement.id), 'settings-playback-title');
  await page.locator('#settings-find-trigger').click();
  await page.locator('#settings-find-input').fill('zzzz');
  assert.equal((await finder(page)).empty, '没有匹配的设置');
  await page.keyboard.press('Escape');
  const closed = await finder(page);
  assert.deepEqual([closed.hidden, closed.active], [true, 'settings-find-trigger']);
  // The mark is brief.
  await page.waitForFunction(() => !document.querySelector('#host-workspace-settings .is-find-target'), null, {timeout: 3000});
});

test('14 settings finder opens with motion only when allowed and stays off phone pages', {skip, timeout: 120000}, async t => {
  const {page} = await open(t, 'desktop', {reducedMotion: 'no-preference'});
  await openSettings(page);
  await page.locator('#settings-find-trigger').click();
  assert.equal((await finder(page)).animation, 'settings-find-in');
  await page.mouse.click(20, 880);
  assert.equal((await finder(page)).hidden, true, 'an outside press closes the finder');
  const phone = await open(t, 'phone', {width: 390, height: 844});
  await phone.page.locator('[data-android-page="my"]').click();
  await phone.page.locator('#android-open-settings').click();
  await phone.page.locator('#host-workspace-settings').waitFor({state: 'visible'});
  assert.equal(await phone.page.locator('.settings-find').evaluate(node => getComputedStyle(node).display), 'none');
});
