// Gacha pool settings scope picker (shared catalog-categories.js) on the desktop
// Host dialog and the Remote sheet against the real native Host: My pool /
// Category / Tag segments, 16:9 Discover covers (4 columns on desktop, 2 on a
// phone), 44px tag pills, the selected summary, retained nodes and the save
// busy guard.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync, readFileSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
const catalog = JSON.parse(readFileSync(path.join(root, 'static/catalog-categories.json'), 'utf8'));
let alpha;
before(async () => { if (!skip) alpha = alphaBinary || await buildNativeAlpha(); }, {timeout: 300000});

async function open(t, role, {theme = 'light', lang = 'zh', platform = 'desktop', viewport, sources = 1} = {}) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Gacha scope 中文 & '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally {
      try { await host?.close(); }
      finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Alice'});
  browser = await chromium.launch({headless: true});
  const remote = role === 'remote';
  const context = await browser.newContext(remote || platform !== 'desktop'
    ? {viewport: viewport || {width: 360, height: 740}, hasTouch: true}
    : {viewport: viewport || {width: 1280, height: 800}});
  if (!remote) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  const saves = [];
  let saveGate = null, loadGate = null;
  let saved = {scope: 'pool', uid_weight: 50, favlist_weight: 50, excluded_uids: [], excluded_favlist_folders: []};
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (!remote && ['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', `data-host-platform="${platform}"`)});
    }
    if (url.pathname === '/api/gatcha/pool-config') {
      if (route.request().method() === 'POST') {
        saves.push(route.request().postDataJSON());
        await saveGate;
        saved = {...saved, ...saves.at(-1)};
      } else await loadGate;
      return route.fulfill({json: {ok: true, data: {...saved,
        uid_options: Array.from({length: sources}, (_, i) => ({uid: String(123 + i), name: 'Fixture UP', count: 4})),
        favlist_folder_options: Array.from({length: sources}, (_, i) => ({id: String(456 + i), title: 'Fixture folder', count: 2}))}}});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  if (remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Alice', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  } else if (platform === 'desktop') {
    await page.locator('#work-rail-random').click();
  }
  await page.evaluate(([lang, theme]) => { setLanguage(lang); applyTheme(theme); }, [lang, theme]);
  const openSettings = async () => {
    await page.locator('#gatcha-pool-config-toggle').evaluate(node => node.click());
    await page.waitForFunction(() => {
      const tabs = document.querySelector('[data-gatcha-scope-tabs]');
      return tabs && !tabs.hidden && !tabs.querySelector('button').disabled;
    });
    // The dialog starts to grow into place on the next frame; a size taken before the end is a smaller one.
    await page.evaluate(async () => { for (let frame = 0; frame < 2; frame += 1) await new Promise(requestAnimationFrame);
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished)); });
  };
  await openSettings();
  return {page, saves, openSettings, holdSaves: () => { let release; saveGate = new Promise(r => { release = r; }); return release; },
    holdLoads: () => { let release; loadGate = new Promise(r => { release = r; }); return release; },
    save: remote ? '#gatcha-pool-config-sheet-save' : '#gatcha-pool-config-modal-save'};
}

const value = page => page.locator('#gatcha-pool-scope').inputValue();
const tab = (page, view) => page.locator(`[data-scope-view="${view}"]`);
const option = (page, key) => page.locator(`[data-scope-value="${key}"]`);
// A phone shows one of the two source lists at a time.
const personalVisible = page => page.locator('[data-gatcha-personal-pool]').evaluateAll(nodes => nodes.filter(n => !n.matches('.pool-config-sides') &&
  (innerWidth >= 600 || !n.dataset.poolKind || n.dataset.poolKind === n.closest('.pool-config-body').dataset.poolSide)).map(n => n.getClientRects().length > 0));

for (const role of ['host', 'remote']) {
  test(`${role} scope picker shows Discover covers, tag pills and the chosen summary`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, role);
    // Three 48px segments on the shared segmented surface; My pool shows the personal pool.
    const tabs = await page.locator('[data-gatcha-scope-tabs]').evaluate(node => ({
      role: node.getAttribute('role'), label: node.getAttribute('aria-label'),
      tabs: [...node.children].map(n => ({view: n.dataset.scopeView, h: n.offsetHeight, selected: n.getAttribute('aria-selected'), text: n.textContent})),
    }));
    assert.equal(tabs.role, 'tablist');
    assert.equal(tabs.label, await page.evaluate(() => t('gatcha.scope')));
    assert.deepEqual(tabs.tabs.map(x => [x.view, x.h, x.selected]), [['pool', 48, 'true'], ['category', 48, 'false'], ['tag', 48, 'false']]);
    assert.deepEqual(tabs.tabs.map(x => x.text), await page.evaluate(() => ['gatcha.scopePool', 'gatcha.scopeCategory', 'gatcha.scopeTag'].map(k => t(k))));
    assert.equal(await page.locator('[data-gatcha-scope-panel]').isVisible(), false);
    assert.ok((await personalVisible(page)).every(Boolean));
    assert.equal(await page.locator('[data-gatcha-scope-summary]').textContent(), await page.evaluate(() => t('gatcha.scopeSummary').replace('{name}', t('gatcha.scopePool'))));

    // Browsing a view does not change the saved scope until a cover is chosen.
    await tab(page, 'category').click();
    assert.equal(await value(page), 'pool');
    assert.ok((await personalVisible(page)).every(visible => !visible), 'browsing categories hides the personal pool');
    const grid = await page.locator('.gatcha-scope-grid').evaluate(node => {
      const cards = [...node.querySelectorAll('.gatcha-scope-card')];
      const lefts = new Set(cards.slice(0, 8).map(card => Math.round(card.getBoundingClientRect().left)));
      return {
        columns: lefts.size,
        ratios: cards.map(card => { const r = card.getBoundingClientRect(); return r.width / r.height; }),
        keys: cards.map(card => card.dataset.scopeValue),
        covers: cards.map(card => new URL(card.querySelector('img').src).pathname),
        classes: cards[0].className,
      };
    });
    assert.equal(grid.columns, role === 'remote' ? 2 : 4);
    assert.ok(grid.ratios.every(ratio => Math.abs(ratio - 16 / 9) < 0.03), JSON.stringify(grid.ratios));
    assert.match(grid.classes, /category-browser-card/, 'reuses the Discover cover card');
    const expected = catalog.categories.map((c, i) => [c, i]).filter(([c]) => c.gatcha);
    assert.deepEqual(grid.keys, expected.map(([c]) => `category:${c.key}`));
    assert.deepEqual(grid.covers, expected.map(([, i]) => `/pic/cat_${i + 1}.jpg`));
    const loaded = await page.locator('.gatcha-scope-card img').first().evaluate(async image => { await image.decode(); return image.naturalWidth; });
    assert.ok(loaded > 0);

    const fantasy = catalog.categories.find(c => c.key === 'fantasy');
    const card = option(page, 'category:fantasy');
    const cardNode = await card.elementHandle();
    await card.click();
    assert.equal(await value(page), 'category:fantasy');
    assert.equal(await card.getAttribute('aria-pressed'), 'true');
    assert.equal(await page.locator('.gatcha-scope-card[aria-pressed="true"]').count(), 1);
    await page.waitForFunction(() => getComputedStyle(document.querySelector('.gatcha-scope-card[aria-pressed="true"] .gatcha-scope-check')).opacity === '1');
    const ring = await card.evaluate(node => getComputedStyle(node, '::after').borderTopColor);
    assert.notEqual(ring, 'rgba(0, 0, 0, 0)');
    assert.equal(await page.locator('[data-gatcha-scope-summary]').textContent(), await page.evaluate(count =>
      t('gatcha.scopeSummaryCount', {count}).replace('{name}', t('search.category.fantasy')), fantasy.count));
    assert.equal(await page.locator('[data-gatcha-scope-summary] strong').textContent(), await page.evaluate(() => t('search.category.fantasy')));

    // Tags are 44px pills with their song counts.
    await tab(page, 'tag').click();
    assert.equal(await page.locator('.gatcha-scope-grid').isVisible(), false);
    const pills = await page.locator('.gatcha-scope-tag').evaluateAll(nodes => nodes.map(n => ({h: n.offsetHeight, text: n.textContent})));
    assert.equal(pills.length, catalog.gatcha_tags.length);
    assert.ok(pills.every(p => p.h === 44));
    assert.deepEqual(pills.map(p => p.text), catalog.gatcha_tags.map(e => `${e.tag}${e.count}`));
    await option(page, 'tag:偶像').click();
    assert.equal(await value(page), 'tag:偶像');
    assert.equal(await card.getAttribute('aria-pressed'), 'false');
    const pillStyle = await option(page, 'tag:偶像').evaluate(n => getComputedStyle(n).fontWeight);
    assert.equal(pillStyle, '700');

    // Re-rendering for an unrelated update keeps the view, nodes and focus.
    await option(page, 'tag:偶像').focus();
    await page.evaluate(role => role === 'remote' ? renderPoolConfigSheet() : renderPoolConfigModal(), role);
    assert.equal(await tab(page, 'tag').getAttribute('aria-selected'), 'true');
    assert.equal(await option(page, 'tag:偶像').evaluate(n => n === document.activeElement), true);
    assert.equal(await option(page, 'category:fantasy').evaluate((n, original) => n === original, cardNode), true);

    // Keyboard: arrows move between segments; My pool restores the personal pool.
    await tab(page, 'tag').focus();
    await page.keyboard.press('ArrowLeft');
    assert.equal(await tab(page, 'category').evaluate(n => n === document.activeElement && n.getAttribute('aria-selected') === 'true'), true);
    assert.equal(await value(page), 'tag:偶像');
    await page.keyboard.press('Home');
    assert.equal(await value(page), 'pool');
    assert.ok((await personalVisible(page)).every(Boolean));
    assert.equal(await page.locator('[data-gatcha-scope-panel]').isVisible(), false);

    // Languages relabel the existing nodes in place.
    await page.evaluate(() => setLanguage('ja'));
    await page.evaluate(role => role === 'remote' ? renderPoolConfigSheet() : renderPoolConfigModal(), role);
    assert.equal(await tab(page, 'tag').textContent(), await page.evaluate(() => t('gatcha.scopeTag')));
    assert.equal(await option(page, 'category:fantasy').locator('.category-browser-card-name').textContent(), await page.evaluate(() => t('search.category.fantasy')));
    assert.equal(await option(page, 'category:fantasy').evaluate((n, original) => n === original, cardNode), true);
    await cardNode.dispose();
  });

  test(`${role} scope picker saves once, stays disabled while saving and reopens on the saved view`, {skip, timeout: 120000}, async t => {
    const {page, saves, holdSaves, save, openSettings} = await open(t, role, {theme: 'dark'});
    await tab(page, 'category').click();
    await option(page, 'category:vocaloid').click();
    const release = holdSaves();
    await page.locator(save).evaluate(n => { n.click(); n.click(); });
    await page.waitForFunction(selector => document.querySelector(selector).getAttribute('aria-busy') === 'true', save);
    const disabled = await page.evaluate(() => [...document.querySelectorAll('[data-scope-view], [data-scope-value]')].every(n => n.disabled));
    assert.equal(disabled, true, 'the picker is inert while saving');
    await option(page, 'category:fantasy').evaluate(n => n.click());
    assert.equal(await value(page), 'category:vocaloid');
    release();
    await page.locator('[data-gatcha-scope-tabs]').waitFor({state: 'hidden'});
    assert.equal(saves.length, 1);
    assert.equal(saves[0].scope, 'category:vocaloid');
    assert.equal(saves[0].uid_weight, 50);

    // Reopening starts on the saved scope's own view, with that cover visible.
    // The pointer leaves the cover it pressed, whose hover lift would move it past the edge.
    await page.mouse.move(0, 0);
    await openSettings();
    assert.equal(await tab(page, 'category').getAttribute('aria-selected'), 'true');
    assert.equal(await option(page, 'category:vocaloid').getAttribute('aria-pressed'), 'true');
    const inView = await option(page, 'category:vocaloid').evaluate(node => {
      const panel = node.closest('[data-gatcha-scope-panel]').getBoundingClientRect(), r = node.getBoundingClientRect();
      return r.top >= panel.top - 1 && r.bottom <= panel.bottom + 1;
    });
    assert.equal(inView, true);
    // Reset returns to My pool.
    await page.locator(role === 'remote' ? '#gatcha-pool-config-sheet-reset' : '#gatcha-pool-config-modal-reset').click();
    assert.equal(await value(page), 'pool');
    assert.equal(await tab(page, 'pool').getAttribute('aria-selected'), 'true');
    assert.ok((await personalVisible(page)).every(Boolean));
  });
}

for (const role of ['host', 'remote']) {
  test(`${role} pool settings lock while pending and ignore a save from an earlier opening`, {skip, timeout: 120000}, async t => {
    const {page, saves, holdSaves, holdLoads, save} = await open(t, role);
    const dialog = page.locator(role === 'remote' ? '#gatcha-pool-config-sheet' : '#gatcha-pool-config-modal');
    const cancel = page.locator(role === 'remote' ? '#gatcha-pool-config-sheet-cancel' : '#gatcha-pool-config-modal-cancel');
    const locked = () => page.evaluate(() => [document.querySelector('#gatcha-pool-weight-slider'),
      ...document.querySelectorAll('input[name="gatcha-pool-uid"], input[name="gatcha-pool-favlist"]')].every(node => node.disabled));
    // Mark the moment after the page has handled a save's reply.
    await page.evaluate(() => {
      const original = savePoolConfig;
      window.settledSaves = 0;
      savePoolConfig = async (...args) => {
        try { return await original(...args); }
        finally { setTimeout(() => { window.settledSaves += 1; }); }
      };
    });
    const releaseSave = holdSaves();
    await page.locator(save).click();
    await page.waitForFunction(() => state.poolConfigSaving);
    assert.equal(await locked(), true, 'the values being saved cannot change');
    await cancel.click();
    await dialog.waitFor({state: 'hidden'});

    const releaseLoad = holdLoads();
    await page.locator('#gatcha-pool-config-toggle').evaluate(node => node.click());
    await dialog.waitFor({state: 'visible'});
    assert.equal(await locked(), true, 'nothing can be changed before the saved values arrive');
    releaseLoad();
    await page.waitForFunction(() => !document.querySelector('#gatcha-pool-weight-slider').disabled);
    releaseSave();
    await page.waitForFunction(() => window.settledSaves === 1);
    assert.equal(await page.evaluate(role => role === 'remote' ? state.poolConfigSheetOpen
      : !elements.poolConfigModal.classList.contains('hidden'), role), true, 'the earlier save leaves the new dialog open');
    assert.equal(await locked(), false);

    await page.locator(save).click();
    await page.waitForFunction(() => window.settledSaves === 2);
    assert.equal(saves.length, 2);
    assert.deepEqual(await page.evaluate(() => [(elements.toastMessage || elements.appToast).textContent, elements.appToast.classList.contains('hidden')]),
      [await page.evaluate(() => t('gatcha.poolSaved')), false]);
    await dialog.waitFor({state: 'hidden'});
  });
}

for (const [role, platform, width, height] of [['host', 'desktop', 1440, 900], ['host', 'ios', 744, 1133], ['remote', 'desktop', 820, 1180], ['remote', 'desktop', 360, 740], ['host', 'android', 851, 393]]) {
  test(`${role} ${platform} ${width}x${height} the scope tabs stay put when a shorter list is chosen`, {skip, timeout: 60000}, async t => {
    const {page, openSettings} = await open(t, role, {platform, viewport: {width, height}});
    const places = () => page.evaluate(() => { const of = node => { const r = node.getBoundingClientRect(); return [Math.round(r.top), Math.round(r.bottom)]; };
      const tabs = document.querySelector('[data-gatcha-scope-tabs]'), card = tabs.parentElement, actions = card.querySelector('.selection-modal-actions, .binding-sheet-actions');
      return {tabs: of(tabs), card: of(card), actions: of(actions), overflow: card.scrollHeight - card.clientHeight}; });
    await tab(page, 'category').click();
    // The frame is held in whole pixels, so an edge may round the other way.
    const held = (now, was, label) => { for (const key of ['tabs', 'card', 'actions']) assert.ok(now[key].every((v, k) => Math.abs(v - was[key][k]) <= 1), JSON.stringify([label, now, was])); };
    const tall = await places();
    for (const view of ['tag', 'pool', 'category', 'tag']) {
      await tab(page, view).click();
      held(await places(), tall, view);
    }
    assert.ok(tall.card[1] <= height && tall.actions[1] <= tall.card[1], JSON.stringify(tall));
    if (width === 851) {
      await tab(page, 'pool').click();
      await page.setViewportSize({width, height: height - 40});
      const low = await places();
      assert.ok(low.card[1] <= height - 40 && low.actions[1] <= low.card[1] && low.overflow <= 0, JSON.stringify(low));
      await page.setViewportSize({width, height});
    }
    // The sentence about a long name takes two lines; a short one gives the second back to the list.
    await tab(page, 'category').click();
    const chosen = await page.evaluate(() => { setLanguage('en'); const name = [...document.querySelectorAll('[data-gatcha-scope-tabs] ~ .gatcha-scope-panel .gatcha-scope-card')].sort((a, b) => b.textContent.length - a.textContent.length)[0]; name.click(); return document.querySelector('.gatcha-scope-summary strong').textContent; });
    const long = await places();
    await tab(page, 'pool').click();
    held(await places(), long, chosen);
    // The next opening starts from its own content again.
    await tab(page, 'pool').click();
    await page.keyboard.press('Escape');
    await page.locator('[data-gatcha-scope-tabs]').waitFor({state: 'hidden'});
    await openSettings();
    const again = await places();
    assert.ok(again.card[1] - again.card[0] <= tall.card[1] - tall.card[0]);
    if (width === 744) assert.ok(again.card[1] - again.card[0] < tall.card[1] - tall.card[0] - 60, JSON.stringify([again, tall]));
  });
}

// The dialog keeps the height of its tallest view; a short list used to hand the rest to the rows above it.
for (const [role, platform] of [['host', 'ios'], ['host', 'android'], ['remote', 'desktop']]) test(`${role} ${platform} a short pool keeps its rows together after the categories`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, role, {platform, sources: 1, viewport: {width: 390, height: 844}});
  const read = () => page.evaluate(() => {
    const box = selector => document.querySelector(selector).getBoundingClientRect(), list = box('#gatcha-pool-uid-options'), tools = box('#gatcha-pool-uid-select-all');
    return {body: box('.pool-config-body').height, caption: box('#gatcha-pool-weight-slider').top - box('.pool-weight-scale').top, tabs: box('.pool-config-sides').top - box('.pool-weight-scale').top,
      segment: box('.pool-config-sides').height, tools: list.top - tools.bottom};
  });
  const views = page.locator('[data-gatcha-scope-tabs] [data-scope-view]');
  const before = await read();
  await views.nth(1).click(); await page.locator('[data-gatcha-scope-panel]').waitFor({state: 'visible'});
  await views.nth(0).click(); await page.locator('#gatcha-pool-weight-slider').waitFor({state: 'visible'});
  const after = await read(), detail = JSON.stringify({before, after});
  assert.ok(after.body > before.body + 40, 'the dialog kept the height of the categories ' + detail);
  assert.deepEqual({...after, body: 0}, {...before, body: 0}, detail);
  assert.ok(after.segment <= 50 && after.tools <= 14, detail);
});

test('a pool dialog that turns narrow shows the source list the keyboard is in', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, 'remote');
  const shown = () => page.evaluate(() => [...document.querySelectorAll('.pool-config-body [data-pool-kind]')].filter(node => node.checkVisibility()).map(node => node.dataset.poolKind));
  await page.setViewportSize({width: 820, height: 1180});
  assert.deepEqual((await shown()).sort(), ['favlist', 'uid']);
  await page.locator('[data-pool-kind="favlist"] :is(button, input):enabled').first().focus();
  await page.setViewportSize({width: 393, height: 852});
  assert.deepEqual(await shown(), ['favlist']);
  assert.equal(await page.evaluate(() => document.activeElement.checkVisibility() && Boolean(document.activeElement.closest('[data-pool-kind="favlist"]'))), true);
});

test('Remote scope picker has no hover-only styling', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, 'remote');
  await tab(page, 'category').click();
  for (const selector of ['[data-scope-value="category:hotBlood"]', '[data-scope-view="tag"]']) {
    const style = () => page.locator(selector).evaluate(n => { const s = getComputedStyle(n); return [s.backgroundColor, s.borderColor, s.color, s.transform, s.boxShadow].join('|'); });
    const before = await style();
    await page.locator(selector).hover();
    assert.equal(await style(), before, selector);
  }
});

// The segments keep the shared request contract (content-sized minimum, then
// spare width shared), so no translated label leaves its segment on phones.
for (const [role, platform, width, height] of [['host', 'android', 360, 734], ['remote', 'desktop', 360, 734], ['remote', 'desktop', 390, 844]]) {
  test(`${role} ${width}px scope segments keep every language inside its segment`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, role, {platform, viewport: {width, height}});
    for (const lang of ['zh', 'en', 'ja']) {
      await page.evaluate(lang => setLanguage(lang), lang);
      await page.evaluate(role => role === 'remote' ? renderPoolConfigSheet() : renderPoolConfigModal(), role);
      await page.waitForTimeout(250);
      const fit = await page.locator('[data-gatcha-scope-tabs]').evaluate(track => {
        const t = track.getBoundingClientRect();
        return {track: {left: t.left, right: t.right}, tabs: [...track.children].map(tab => {
          const b = tab.getBoundingClientRect(), range = document.createRange();
          range.selectNodeContents(tab);
          const text = range.getBoundingClientRect();
          return {text: tab.textContent, scroll: tab.scrollWidth, client: tab.clientWidth, left: b.left, right: b.right, textLeft: text.left, textRight: text.right};
        })};
      });
      const detail = lang + ' ' + JSON.stringify(fit);
      for (const [i, tab] of fit.tabs.entries()) {
        assert.ok(tab.scroll <= tab.client, 'no overflow: ' + detail);
        assert.ok(tab.textLeft >= tab.left - 0.5 && tab.textRight <= tab.right + 0.5, 'text stays inside its segment: ' + detail);
        assert.ok(tab.left >= fit.track.left - 0.5 && tab.right <= fit.track.right + 0.5, 'segment stays inside the track: ' + detail);
        if (i) assert.ok(fit.tabs[i - 1].right <= tab.left + 0.5, 'segments do not overlap: ' + detail);
      }
    }
  });
}

// Measure selected tag text and the selected category’s SVG stroke separately in
// every theme, measured on the rendered colors over the dialog surface.
for (const role of ['host', 'remote']) {
  test(`${role} selected tag and category check stay legible in every theme`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, role);
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      const measure = async (kind, value) => {
        await tab(page, kind).click();
        const selected = option(page, value);
        await selected.click();
        assert.equal(await selected.getAttribute('aria-pressed'), 'true');
        const mark = kind === 'category' ? selected.locator('.gatcha-scope-check') : selected;
        await mark.scrollIntoViewIfNeeded();
        return mark.evaluate(async (node, kind) => {
          await Promise.all(node.getAnimations().map(animation => animation.finished));
          const svg = node.querySelector('svg');
          const style = getComputedStyle(node);
          const canvas = document.createElement('canvas'), ctx = canvas.getContext('2d');
          const paint = color => { ctx.fillStyle=color; ctx.fillRect(0,0,1,1); };
          const lum = () => {
            const rgb=[...ctx.getImageData(0,0,1,1).data].slice(0,3).map(n=>n/255)
              .map(n=>n<=.04045?n/12.92:((n+.055)/1.055)**2.4);
            return rgb[0]*.2126+rgb[1]*.7152+rgb[2]*.0722;
          };
          paint('rgb('+getComputedStyle(document.documentElement).getPropertyValue('--modal-surface-rgb')+')');
          paint(style.backgroundColor);
          const bg=lum();
          paint(kind==='category' ? getComputedStyle(svg).stroke : style.color);
          const fg=lum();
          return {ratio:(Math.max(bg,fg)+.05)/(Math.min(bg,fg)+.05),
            visible:node.getBoundingClientRect().width>0 && style.visibility==='visible' && +style.opacity===1
              && (kind!=='category' || svg.getBBox().width>0 && parseFloat(getComputedStyle(svg).strokeWidth)>0)};
        },kind);
      };
      const tag=await measure('tag','tag:偶像'), check=await measure('category','category:fantasy');
      assert.ok(tag.visible && tag.ratio>=4.5,theme+' selected text '+JSON.stringify(tag));
      assert.ok(check.visible && check.ratio>=3,theme+' selected graphic '+JSON.stringify(check));
    }
  });

  test(`${role} Reset while browsing categories returns to the reset personal pool`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, role);
    const slider = page.locator('#gatcha-pool-weight-slider');
    await slider.focus();
    await slider.press('Home');
    await page.locator('input[name="gatcha-pool-uid"]').uncheck();
    await tab(page, 'category').click();
    assert.ok((await personalVisible(page)).every(visible => !visible));
    await page.locator(role === 'remote' ? '#gatcha-pool-config-sheet-reset' : '#gatcha-pool-config-modal-reset').click();
    assert.equal(await value(page), 'pool');
    assert.equal(await tab(page, 'pool').getAttribute('aria-selected'), 'true', 'Reset shows My pool');
    assert.equal(await page.locator('[data-gatcha-scope-panel]').isVisible(), false);
    assert.ok((await personalVisible(page)).every(Boolean), 'the reset personal pool is visible');
    assert.equal(await slider.inputValue(), '50');
    assert.equal(await page.locator('input[name="gatcha-pool-uid"]').isChecked(), true);
  });
}

// A long pool never squeezes the draw weight away: the slider keeps its touch
// height, and both source lists stay readable or reachable in one scroller.
for (const [role, platform, width, height, lang] of [['remote', 'desktop', 393, 852, 'zh'], ['remote', 'desktop', 360, 740, 'en'],
  ['remote', 'desktop', 852, 393, 'zh'], ['remote', 'desktop', 820, 1180, 'ja'], ['host', 'android', 393, 852, 'zh'], ['host', 'android', 360, 740, 'en'],
  ['host', 'ios', 852, 393, 'ja'], ['host', 'ios', 1024, 768, 'ja'], ['host', 'desktop', 700, 600, 'ja']]) {
  test(`${role} ${platform} ${width}x${height} long pool keeps its slider and both lists`, {skip, timeout: 60000}, async t => {
    const {page} = await open(t, role, {platform, lang, sources: 14, viewport: {width, height}});
    // A Windows laptop with a touch screen: the desktop dialog, 44px targets.
    if (role === 'host' && platform === 'desktop') await (await page.context().newCDPSession(page)).send('Emulation.setTouchEmulationEnabled', {enabled: true});
    const measured = await page.evaluate(async () => {
      const slider = document.querySelector('#gatcha-pool-weight-slider'), panel = document.querySelector('.gatcha-pool-config-card, .pool-config-sheet .binding-sheet-panel');
      const frames = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const scrollers = node => { const out = []; for (let n = node.parentElement; n && n !== panel; n = n.parentElement)
        if (/auto|scroll/.test(getComputedStyle(n).overflowY) && n.scrollHeight > n.clientHeight + 1) out.push(n); return out; };
      const shown = node => { let r = node.getBoundingClientRect(), top = r.top, bottom = r.bottom;
        for (let n = node.parentElement; panel.contains(n); n = n.parentElement) if (n.getClientRects().length && getComputedStyle(n).overflowY !== 'visible') { const c = n.getBoundingClientRect(); top = Math.max(top, c.top); bottom = Math.min(bottom, c.bottom); }
        return Math.max(0, bottom - top); };
      await Promise.all(document.getAnimations().map(animation => animation.finished.catch(() => {}))); await frames();
      const caption = document.querySelector('.pool-weight-scale, #gatcha-pool-weight-label').getBoundingClientRect();
      const result = {slider: shown(slider), sliderHeight: slider.offsetHeight, lists: [], tops: [],
        under: caption.top - document.querySelector('[data-gatcha-scope-tabs]').getBoundingClientRect().bottom};
      for (const id of ['gatcha-pool-uid-options', 'gatcha-pool-favlist-options']) { const list = document.getElementById(id);
        result.tops.push({list: list.getBoundingClientRect().top, left: list.getBoundingClientRect().left, head: list.previousElementSibling.querySelector('h3').getBoundingClientRect().top}); }
      for (const id of ['gatcha-pool-uid-options', 'gatcha-pool-favlist-options']) {
        const list = document.getElementById(id), first = list.firstElementChild, last = list.lastElementChild;
        if (innerWidth < 600) { document.querySelector(`.pool-config-sides [aria-controls="${id}"]`).click(); await frames(); }
        first.scrollIntoView({block: 'nearest'}); await frames();
        const start = shown(first) / first.getBoundingClientRect().height;
        last.scrollIntoView({block: 'nearest'}); await frames();
        result.lists.push({rows: [...list.children].filter(row => shown(row) > row.getBoundingClientRect().height - 1).length, start, end: shown(last) / last.getBoundingClientRect().height,
          over: Math.max(...[...list.children].map(row => row.scrollHeight - row.clientHeight)),
          framed: list.closest('.pool-config-column, .pool-config-section').getBoundingClientRect().bottom >= last.getBoundingClientRect().bottom || /auto|scroll/.test(getComputedStyle(list).overflowY), scrollers: scrollers(first).length});
      }
      return result;
    });
    const detail = JSON.stringify(measured);
    assert.ok(measured.slider >= measured.sliderHeight - 1 && (platform === 'desktop' && role === 'host' || measured.sliderHeight >= 44), detail);
    // One gap under the tabs, as between the groups below: the lists need the height.
    if (width < 600) assert.ok(measured.under >= 12 && measured.under <= 20, detail);
    // Where the dialog has the width, both lists stand side by side from one line.
    const [uid, favorites] = measured.tops;
    if (width >= 600) assert.ok(uid.head === favorites.head && uid.list === favorites.list && uid.left < favorites.left, detail);
    if (width >= 800 && height >= 700) for (const list of measured.lists) assert.ok(list.rows >= 3, 'a tablet shows several sources of each kind ' + detail);
    for (const list of measured.lists) {
      assert.ok(list.start > .98 && list.end > .98, 'every source can be shown whole ' + detail);
      assert.ok(list.over <= 1, 'a source keeps both of its lines inside its card ' + detail);
      assert.ok(list.framed, 'the last source is still inside its column ' + detail);
      assert.equal(list.scrollers, 1, 'one scroller at a time ' + detail);
    }
    // Browsing categories hands the whole space to the covers: no personal list
    // stays, and nothing invisible lies over a cover.
    await tab(page, 'category').click();
    assert.ok((await personalVisible(page)).every(visible => !visible), 'categories hide the personal lists');
    assert.equal(await page.locator('.gatcha-scope-card').first().evaluate(card => { const r = card.getBoundingClientRect(); return card.contains(document.elementFromPoint(r.x + r.width / 2, r.y + 12)); }), true, 'a cover takes its own tap');
  });
}

// Category titles keep a bottom safe band: no line of any title may reach the
// check mark's area (its layout box, ignoring the entry scale), in any client
// width, language or theme, and every title keeps its complete text. A title
// that a wide fallback font needs three lines for is clamped to two visible
// lines with its full text still in the DOM (and accessible name).
for (const [role, platform, width, height] of [['host', 'android', 360, 734], ['host', 'android', 412, 915], ['host', 'desktop', 1280, 800],
  ['remote', 'desktop', 360, 734], ['remote', 'desktop', 390, 844]]) {
  test(`${role} ${platform} ${width}px category titles never meet the check mark`, {skip, timeout: 180000}, async t => {
    const {page} = await open(t, role, {platform, viewport: {width, height}});
    await tab(page, 'category').click();
    for (const lang of ['zh', 'en', 'ja']) for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(([lang, theme]) => { setLanguage(lang); applyTheme(theme); }, [lang, theme]);
      await page.evaluate(role => role === 'remote' ? renderPoolConfigSheet() : renderPoolConfigModal(), role);
      await page.evaluate(() => document.fonts.ready);
      const report = await page.evaluate(() => [...document.querySelectorAll('.gatcha-scope-card')].map(card => {
        const c = card.getBoundingClientRect(), check = card.querySelector('.gatcha-scope-check');
        const zone = {left: c.left + check.offsetLeft, top: c.top + check.offsetTop, right: c.left + check.offsetLeft + check.offsetWidth, bottom: c.top + check.offsetTop + check.offsetHeight};
        const name = card.querySelector('.category-browser-card-name'), range = document.createRange();
        range.selectNodeContents(name);
        const outer = name.getBoundingClientRect();
        // Only lines painted inside the clip (the padding box: overflow clips
        // at the padding edge, not the border) count.
        const box = {top: outer.top + name.clientTop, bottom: outer.top + name.clientTop + name.clientHeight};
        const lines = [...range.getClientRects()].filter(r => r.width && r.bottom > box.top + 0.5 && r.top < box.bottom - 0.5);
        const hit = lines.some(r => r.left < zone.right && r.right > zone.left && r.top < zone.bottom && r.bottom > zone.top);
        const lineHeight = parseFloat(getComputedStyle(name).lineHeight);
        const painted = new Set(lines.map(r => Math.round(r.top))).size;
        return {key: card.dataset.scopeValue.slice(9), text: name.textContent, hit, truncated: name.scrollHeight > name.clientHeight + 1,
          painted, clamped: name.clientHeight <= 2 * lineHeight + 7, label: card.textContent.includes(name.textContent),
          expected: t('search.category.' + card.dataset.scopeValue.slice(9))};
      }));
      const detail = `${lang} ${theme}`;
      assert.equal(report.length, 39, detail);
      assert.deepEqual(report.filter(r => r.hit).map(r => r.text), [], detail + ' titles overlapping the check');
      assert.deepEqual(report.filter(r => r.text !== r.expected).map(r => r.key), [], detail + ' titles keep their full text');
      const truncated = report.filter(r => r.truncated).map(r => r.text);
      if (truncated.length) t.diagnostic(`${detail}: clamped to two lines ${JSON.stringify(truncated)}`);
      assert.deepEqual(report.filter(r => r.painted > 2 || !r.clamped).map(r => r.text), [], detail + ' titles show at most two lines');
      assert.deepEqual(report.filter(r => !r.label).map(r => r.key), [], detail + ' each card keeps its full title as its accessible text');
    }
  });
}
