// Real Chromium/Linux WebKit with selected missing capabilities, not an iOS
// version emulator or device qualification. Host integration uses actual Rust.
import assert from 'node:assert/strict';
import {createServer} from 'node:http';
import {readFileSync, rmSync} from 'node:fs';
import path from 'node:path';
import {before, test} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root, workspaceTempDirectory} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

function missingFeatures({all = false, required = false} = {}) {
  window.compatNative = {animate: Element.prototype.animate, children: Element.prototype.replaceChildren,
    at: Array.prototype.at, hasOwn: Object.hasOwn, formRequestSubmit: HTMLFormElement.prototype.requestSubmit,
    inert: Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'inert')};
  if (required) window.ResizeObserver = undefined;
  delete HTMLElement.prototype.inert;
  delete HTMLFormElement.prototype.requestSubmit;
  if (all) {
    Object.defineProperty(Object, 'hasOwn', {configurable: true, writable: true, value: undefined});
    Object.defineProperty(Array.prototype, 'at', {configurable: true, writable: true, value: undefined});
    Object.defineProperty(crypto, 'randomUUID', {configurable: true, value: undefined});
  }
  const supports = CSS.supports.bind(CSS);
  CSS.supports = function (rule, value) {
    if (['container-type: size', 'color: color-mix(in srgb, black, white)'].includes(rule)
      || all && ['selector(:has(*))', 'height: 100dvh'].includes(rule)) return false;
    return arguments.length === 1 ? supports(rule) : supports(rule, value);
  };
}

async function adapterFixture(t, engine, {missing = true, audience = false, required = false} = {}) {
  const server = createServer((request, response) => {
    const filename = request.url.slice(1);
    if (['webview-compat.js', 'webview83.js', 'webview-legacy.css', 'browse-search.js',
      'browse-search.css', 'accent-palette.css'].includes(filename)) {
      response.setHeader('Content-Type', filename.endsWith('.js') ? 'text/javascript' : 'text/css');
      return response.end(readFileSync(path.join(root, 'static', filename)));
    }
    response.setHeader('Content-Type', 'text/html; charset=utf-8');
    response.end(`<!doctype html><html ${audience ? '' : 'data-host-platform="ios"'}><head>
      <script src="/webview-compat.js"></script><link rel="stylesheet" href="/webview-legacy.css">
      <script src="/webview83.js"></script><style>
      :root{--sync-btn-bg:#fff;--ink:#000;--btn-secondary-bg:#fff;--accent:#f00}
      :root[data-theme=dark]{--sync-btn-bg:#222;--ink:#fff;--btn-secondary-bg:#222;--accent:#00d2ff}
      .song-detail-hero{display:grid;grid-template-columns:1fr}
      .tag-letter-button{width:80px;height:44px;background:#fff}
      </style></head><body><div id="background" aria-hidden="false"><button id="inside" tabindex="2">Inside</button></div>
      <button id="outside">Outside</button><button class="tag-letter-button active">Selected</button>
      <div class="request-workspace" style="width:520px;height:200px"><div class="song-detail-hero"><span>Title</span><span>Facts</span></div></div>
      <form class="source-uid-form"><input><button class="source-refresh-button">Refresh</button></form></body></html>`);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => {server.closeAllConnections(); server.close(resolve);}));
  const browser = await engine.launch(); t.after(() => browser.close());
  const context = await browser.newContext({viewport: {width: 700, height: 800}});
  if (missing) await context.addInitScript(missingFeatures, {all: true, required});
  else await context.addInitScript(() => {window.compatNative = {animate: Element.prototype.animate,
    at: Array.prototype.at, hasOwn: Object.hasOwn, inert: Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'inert')};});
  if (audience) await context.addInitScript(() => {window.BilikaraHostPresentation = {platform: 'ios'};});
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${server.address().port}/${audience ? 'controller.html?presentationGeneration=7' : ''}`);
  t.after(() => assert.deepEqual(errors, []));
  return page;
}

for (const engine of [chromium, webkit]) {
  test(`${engine.name()} iOS adapters restore missing input, theme and size behavior without Chromium rewrites`, async t => {
    const page = await adapterFixture(t, engine);
    assert.deepEqual(await page.evaluate(() => [BilikaraWebViewCompatibility.engine,
      document.documentElement.dataset.webviewMode, location.hash, Element.prototype.animate === compatNative.animate,
      typeof crypto.randomUUID, document.documentElement.dataset.legacyEngine,
      [...document.querySelectorAll('link')].some(link => link.href.includes('/compat83/'))]),
    ['webkit', 'legacy', '', true, 'function', undefined, false]);
    assert.deepEqual(await page.evaluate(() => [Object.hasOwn({own: 1}, 'own'), [1, 2].at(-1)]), [true, 2]);
    await page.waitForFunction(() => document.querySelector('.source-uid-form').getAttribute('data-legacy-has')?.includes('r24'));
    await page.waitForFunction(() => document.querySelector('.request-workspace').hasAttribute('data-legacy-wide'));
    assert.equal(await page.locator('.song-detail-hero').evaluate(node => getComputedStyle(node).gridTemplateColumns.split(' ').length), 2);
    await page.locator('.request-workspace').evaluate(node => {node.style.width = '320px';});
    await page.waitForFunction(() => !document.querySelector('.request-workspace').hasAttribute('data-legacy-wide'));
    assert.equal(await page.locator('.song-detail-hero').evaluate(node => getComputedStyle(node).gridTemplateColumns.split(' ').length), 1);
    assert.equal(await page.locator('.request-workspace').evaluate(node => node.style.getPropertyValue('--legacy-cqw')), '3.2px');
    assert.equal(await page.locator('.tag-letter-button').evaluate(node => getComputedStyle(node).backgroundColor), 'rgb(255, 217, 217)');
    await page.evaluate(() => document.documentElement.setAttribute('data-theme', 'dark'));
    await page.waitForFunction(() => getComputedStyle(document.querySelector('.tag-letter-button')).backgroundColor === 'rgb(29, 60, 67)');
    assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--legacy-vh').trim()), '8px');
    await page.setViewportSize({width: 700, height: 600});
    await page.waitForFunction(() => document.documentElement.style.getPropertyValue('--legacy-vh') === '6px');
    await page.evaluate(() => {
      window.compatClicks = 0;
      document.querySelector('#inside').onclick = () => compatClicks++;
      document.querySelector('#outside').focus();
      document.querySelector('#background').inert = true;
      document.querySelector('#inside').click(); document.querySelector('#inside').focus();
    });
    assert.deepEqual(await page.evaluate(() => [compatClicks, document.activeElement.id,
      document.querySelector('#inside').tabIndex, document.querySelector('#background').getAttribute('aria-hidden')]), [0, 'outside', -1, 'true']);
    await page.evaluate(() => {document.querySelector('#background').inert = false; document.querySelector('#inside').click();});
    assert.deepEqual(await page.evaluate(() => [compatClicks, document.querySelector('#inside').tabIndex,
      document.querySelector('#background').getAttribute('aria-hidden')]), [1, 2, 'false']);
  });

  test(`${engine.name()} owned iOS audience chooses the same adapters without changing its generation URL`, async t => {
    const page = await adapterFixture(t, engine, {audience: true});
    assert.equal(await page.evaluate(() => BilikaraWebViewCompatibility.engine), 'webkit');
    assert.equal(new URL(page.url()).hash, '');
    assert.equal(new URL(page.url()).pathname, '/controller.html');
    assert.equal(new URL(page.url()).search, '?presentationGeneration=7');
  });

  test(`${engine.name()} capable iOS documents preserve native implementations`, async t => {
    const page = await adapterFixture(t, engine, {missing: false});
    assert.deepEqual(await page.evaluate(() => [document.documentElement.dataset.webviewMode,
      typeof BilikaraWebViewCompatibility, Element.prototype.animate === compatNative.animate,
      Array.prototype.at === compatNative.at, Object.hasOwn === compatNative.hasOwn,
      Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'inert').get === compatNative.inert.get]),
    ['latest', 'undefined', true, true, true, true]);
  });

  test(`${engine.name()} iOS selection cannot replace a missing required observer`, async t => {
    const page = await adapterFixture(t, engine, {required: true});
    assert.deepEqual(await page.evaluate(() => [typeof BilikaraWebViewCompatibility, typeof ResizeObserver,
      typeof Object.hasOwn, document.documentElement.dataset.webviewMode]), ['undefined', 'undefined', 'undefined', 'latest']);
  });

  for (const nativeSubmit of [false, true]) test(`${engine.name()} contextual clear preserves native form semantics ${nativeSubmit ? 'with' : 'without'} requestSubmit`, async t => {
    const page = await adapterFixture(t, engine);
    await page.addScriptTag({url: '/browse-search.js'});
    await page.addStyleTag({url: '/browse-search.css'});
    await page.evaluate(nativeSubmit => {
      if (nativeSubmit) HTMLFormElement.prototype.requestSubmit = compatNative.formRequestSubmit;
      const section = document.createElement('section'); section.style.width = '400px';
      section.innerHTML = '<div id="search-context">Fixture source</div>'
        + '<form id="compat-search"><input type="search"><button type="submit" name="action" value="search">Search</button></form>'
        + '<input id="search-constraint" type="email" form="compat-search" aria-label="Constraint fixture">';
      document.body.append(section);
      const form = section.querySelector('form'), context = section.querySelector('#search-context');
      window.searchEvents = []; window.searchInvalid = 0;
      window.searchOptions = {key: 'fixture', title: 'Source', query: 'match', loading: false, translate: key => key};
      window.syncSearch = options => {
        Object.assign(searchOptions, options); BilikaraBrowseSearch.sync(form, context, searchOptions);
      };
      // This owner deliberately syncs during the submit event. A failed clear
      // must reopen the still-active filter before the fallback restores inert.
      window.rejectClear = false;
      form.addEventListener('submit', event => {
        event.preventDefault();
        searchEvents.push({query: form.querySelector('input').value, target: event.target.id,
          submitter: [event.submitter.name, event.submitter.value, event.submitter.form === form],
          noValidate: event.submitter.formNoValidate});
        syncSearch({query: rejectClear ? 'still-active' : '', loading: false});
      });
      section.querySelector('#search-constraint').addEventListener('invalid', event => {
        event.preventDefault(); searchInvalid++;
      });
      syncSearch({});
    }, nativeSubmit);
    assert.equal(await page.evaluate(() => typeof HTMLFormElement.prototype.requestSubmit), nativeSubmit ? 'function' : 'undefined');
    const cancel = page.locator('section .browse-search-cancel'), form = page.locator('#compat-search');
    await cancel.click();
    assert.deepEqual(await page.evaluate(() => searchEvents), [{query: '', target: 'compat-search',
      submitter: ['action', 'search', true], noValidate: false}]);
    assert.equal(await form.evaluate(node => node.inert), true);
    assert.equal(await cancel.getAttribute('aria-expanded'), 'false');

    await page.evaluate(() => {syncSearch({query: 'match'}); document.querySelector('#search-constraint').required = true;});
    await cancel.click();
    assert.deepEqual(await page.evaluate(() => [searchEvents.length, searchInvalid]), [1, 1], 'clearing cannot bypass constraint validation');
    await page.evaluate(() => {syncSearch({query: 'match'}); document.querySelector('#compat-search button[type=submit]').formNoValidate = true;});
    await cancel.click();
    assert.deepEqual(await page.evaluate(() => [searchEvents.length, searchEvents[1].noValidate, searchInvalid]), [2, true, 1], 'the actual submitter retains its formnovalidate override');

    await page.evaluate(() => {syncSearch({query: 'match'}); rejectClear = true;});
    await cancel.click();
    assert.equal(await form.locator('input').inputValue(), 'still-active');
    assert.equal(await form.evaluate(node => node.inert), false, 'synchronous owner recovery is not overwritten by stale inert state');
    assert.equal(await cancel.getAttribute('aria-expanded'), 'true');
  });

  test(`${engine.name()} Host frames retain clipping when the clip overflow value is unavailable`, async t => {
    const page = await adapterFixture(t, engine);
    const original = readFileSync(path.join(root, 'static', 'styles.css'), 'utf8');
    // Model an older parser rejecting clip while retaining the preceding
    // supported declaration. CSS.supports alone cannot change the CSS parser.
    const style = await page.addStyleTag({content: original.replace(/overflow:\s*clip\s*;/g, '')});
    await page.evaluate(() => {
      document.body.replaceChildren();
      for (const name of ['app-shell', 'shell-body', 'layout', 'host-content-region']) {
        const frame = document.createElement('div'); frame.className = name;
        frame.style.cssText = 'position:relative;display:block;width:120px;height:60px;padding:0;margin:16px;border:0;';
        const child = document.createElement('button'); child.textContent = 'outside';
        child.style.cssText = 'position:absolute;left:140px;top:10px;width:60px;height:30px;';
        frame.append(child); document.body.append(frame);
      }
    });
    const frames = page.locator('body > div');
    for (const windows of [false, true]) {
      await page.evaluate(value => {document.body.dataset.tauriPlatform = value ? 'windows' : 'ios';}, windows);
      for (const frame of await frames.all()) {
        const result = await frame.evaluate(node => {
          const child = node.firstElementChild, box = child.getBoundingClientRect();
          return {owner: node.className, overflow: getComputedStyle(node).overflow,
            childHit: document.elementFromPoint(box.left + 2, box.top + 2) === child};
        });
        assert.equal(result.overflow, 'hidden', JSON.stringify({windows, ...result}));
        assert.equal(result.childHit, false, 'out-of-frame controls must not remain clickable: ' + JSON.stringify(result));
      }
    }
    // Preserve the current cascade: the shell and content frame use clip,
    // while the newer shared layout deliberately keeps its middle frames hidden.
    await page.evaluate(() => {delete document.body.dataset.tauriPlatform;});
    await style.evaluate((node, original) => {node.textContent = original;}, original);
    assert.deepEqual(await frames.evaluateAll(nodes => nodes.map(node => getComputedStyle(node).overflow)),
      ['clip', 'hidden', 'hidden', 'clip'], 'capable parsers retain the current shared layout overflow behavior');
  });

  test(`${engine.name()} category cover titles retain readable baseline geometry when container-unit declarations are unavailable`, async t => {
    const page = await adapterFixture(t, engine);
    const original = readFileSync(path.join(root, 'static', 'styles.css'), 'utf8');
    // Model loss of these two unsupported declarations before parsing. Merely
    // overriding CSS.supports would leave the modern parser's cqi active.
    const declarations = original.match(/^\s*(?:padding|font-size):[^;\n]*cqi\b[^;\n]*;$/gm);
    assert.equal(declarations?.length, 2);
    const style = await page.addStyleTag({content: original.replace(/^\s*(?:padding|font-size):[^;\n]*cqi\b[^;\n]*;$/gm, '')});
    await page.evaluate(() => {
      const section = document.createElement('section'); section.id = 'compat-cards';
      section.style.cssText = 'display:grid;gap:20px;padding:20px;';
      for (const [width, title] of [[200, '这是一个需要换行显示的较长分类名称测试'], [320, 'Long category title with ordinary word wrapping']]) {
        const card = document.createElement('button'); card.type = 'button'; card.className = 'category-browser-card'; card.style.width = `${width}px`;
        const name = document.createElement('span'); name.className = 'category-browser-card-name'; name.textContent = title;
        card.append(name); section.append(card);
      }
      document.body.replaceChildren(section);
    });
    await page.evaluate(() => document.fonts.ready);
    const cards = page.locator('#compat-cards .category-browser-card');
    for (const card of await cards.all()) {
      const geometry = await card.evaluate(node => {
        const name = node.querySelector('.category-browser-card-name'), style = getComputedStyle(name), box = node.getBoundingClientRect();
        const range = document.createRange(); range.selectNodeContents(name);
        return {font: style.fontSize, padding: style.padding, width: box.width, height: box.height,
          lines: [...range.getClientRects()].map(rect => ({left: rect.left - box.left, right: box.right - rect.right,
            top: rect.top - box.top, bottom: box.bottom - rect.bottom}))};
      });
      assert.equal(geometry.font, '18px'); assert.equal(geometry.padding, '8px');
      assert.ok(Math.abs(geometry.width / geometry.height - 16 / 9) < .01, JSON.stringify(geometry));
      assert.ok(geometry.lines.length >= 2, 'long titles wrap within the cover');
      assert.ok(geometry.lines.every(line => Object.values(line).every(inset => inset >= 7.5)), JSON.stringify(geometry));
    }
    await style.evaluate((node, original) => {node.textContent = original;}, original);
    const enhanced = await cards.locator('.category-browser-card-name').evaluateAll(nodes => nodes.map(node => parseFloat(getComputedStyle(node).fontSize)));
    assert.ok(enhanced[0] > 18 && enhanced[0] < enhanced[1] && enhanced[1] === 34, 'capable parsers keep the existing responsive type scale: ' + JSON.stringify(enhanced));
  });
}

let alpha;
before(async () => {if (process.platform === 'linux') alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();}, {timeout: 300000});
for (const engine of [chromium, webkit]) test(`${engine.name()} iOS capability fallback reaches the real Host, opens a native HTML dialog and restores source searches`,
  {skip: process.platform !== 'linux', timeout: 90000}, async t => {
    const directory = workspaceTempDirectory('ios-webview-compat-');
    let host, browser;
    t.after(async () => {try {await browser?.close();} finally {try {await host?.close();} finally {rmSync(directory, {recursive: true, force: true});}}});
    host = await RunningHost.start(alpha, directory, [directory, path.join(root, 'static')], isolatedEnvironment(directory), true);
    browser = await engine.launch();
    const context = await browser.newContext({viewport: {width: 393, height: 844}, hasTouch: true});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    // This subset matches known missing UI features in 15.4. Rendering remains
    // the installed browser; no claim of running historical Safari is made.
    await context.addInitScript(missingFeatures, {});
    await context.addInitScript(bootstrap => {
      localStorage.setItem('bilikara.update.automatic', 'false');
      if (location.pathname === '/ios-startup.html') window.__TAURI__ = {core: {invoke: async command => {
        if (command !== 'ios_host_status') throw new Error('unexpected startup command');
        return {schema_version: 1, platform: 'ios', backend: 'rust', revision: 0,
          host_api_ready: true, persistence_ready: true, playback: 'unverified', bootstrap_url: bootstrap};
      }}};
    }, host.bootstrapUrl);
    await context.route('**/*', async route => {
      const url = new URL(route.request().url());
      if (url.origin !== host.base) return route.abort();
      if (['/', '/index.html'].includes(url.pathname)) {
        const response = await route.fetch();
        return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="ios"')});
      }
      return route.continue();
    });
    const page = await context.newPage(), errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(host.base + '/ios-startup.html');
    await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
    assert.equal(page.url(), host.base + '/');
    assert.equal(await page.evaluate(() => BilikaraWebViewCompatibility.engine), 'webkit');
    assert.equal(await page.evaluate(() => typeof window.__TAURI__), 'undefined', 'startup IPC is absent from the Host fixture');
    assert.equal(await page.evaluate(() => Element.prototype.animate === compatNative.animate), true);
    await page.locator('[data-android-page="my"]').click();
    await page.locator('#android-open-settings').click();
    await page.locator('#requester-display-style').selectOption('text');
    await page.locator('#android-settings-back').click();
    await page.locator('[data-android-page="queue"]').click();
    await page.locator('[data-android-workspace="history"]').click();
    const entry = page.locator('#history-stats-button');
    await entry.click();
    const panel = page.locator('#play-stats'); await panel.waitFor({state: 'visible'});
    assert.equal(await panel.evaluate(node => node.open && node.matches(':modal')), true);
    assert.equal(await panel.getAttribute('aria-modal'), 'true');
    await panel.locator('[data-act="close"]').click();
    await panel.waitFor({state: 'detached'});
    assert.equal(await entry.evaluate(node => document.activeElement === node), true);

    // Only the catalog transport is a fixture. app.js owns navigation,
    // requests, loading and filter state, using the real shared search control.
    const searchReads = [], songs = [{bvid: 'BV0000000001', title: 'Matching song', owner_name: 'Fixture UP'},
      {bvid: 'BV0000000002', title: 'Another song', owner_name: 'Fixture UP'}];
    let releaseSearch, reportPending;
    const pendingSearch = new Promise(resolve => {reportPending = resolve;});
    await context.route(url => url.origin === host.base && url.pathname === '/api/gatcha/browse', async route => {
      const parameters = new URL(route.request().url()).searchParams, uid = parameters.get('uid') || '', query = parameters.get('q') || '';
      searchReads.push({uid, query});
      if (uid && query === 'Matching') await new Promise(resolve => {releaseSearch = resolve; reportPending();});
      return route.fulfill({json: {ok: true, data: {owners: [{uid: '42', name: 'Fixture UP', count: 2}], selected_uid: uid,
        query, items: uid ? query ? songs.slice(0, 1) : songs : [], has_more: false}}});
    });
    await page.locator('[data-android-page="request"]').click();
    await page.locator('[data-request-view="sources"]').click();
    await page.locator('[data-sources-mode="uids"]').click();
    await page.locator('#follow-up-grid [data-uid="42"]').click();
    await page.waitForFunction(() => !state.followBrowseLoading && state.followBrowseData?.items?.length === 2);
    assert.equal(await page.evaluate(() => typeof HTMLFormElement.prototype.requestSubmit), 'undefined');
    const search = page.locator('#follow-search-form'), cancel = search.locator('..').locator('.browse-search-cancel');
    const initialReads = searchReads.length;
    await cancel.click(); await search.locator('input').fill('unsent draft'); await cancel.click();
    assert.equal(searchReads.length, initialReads, 'closing an unsubmitted draft makes no request');
    assert.equal(await page.evaluate(() => state.followBrowseQuery), '');

    await cancel.click(); await search.locator('input').fill('Matching'); await search.locator('button[type=submit]').click();
    await pendingSearch;
    assert.equal(await cancel.isDisabled(), true); assert.equal(await search.locator('input').isDisabled(), true);
    await cancel.evaluate(node => node.click());
    assert.equal(searchReads.length, initialReads + 1, 'busy cancellation cannot start a second request');
    releaseSearch();
    await page.waitForFunction(() => !state.followBrowseLoading && state.followBrowseQuery === 'Matching');
    assert.equal(await page.locator('#follow-song-results .search-result-item').count(), 1);
    await cancel.click();
    await page.waitForFunction(() => !state.followBrowseLoading && state.followBrowseQuery === '' && state.followBrowseData.items.length === 2);
    assert.deepEqual(searchReads.slice(initialReads).map(read => read.query), ['Matching', '']);
    assert.equal(await page.locator('#follow-song-results .search-result-item').count(), 2, 'the production owner restores the unfiltered results');
    assert.equal(await search.evaluate(node => node.inert), true);
    assert.equal(await cancel.getAttribute('aria-expanded'), 'false');
    assert.deepEqual(errors, []);
  });
