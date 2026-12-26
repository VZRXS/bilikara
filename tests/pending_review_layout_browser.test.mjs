// Offline layout regression: shipped Host DOM/CSS, production review renderer,
// expansion and native result pager. Only card data/transport and card creation
// are fixtures; no backend build or credentials are needed.
import assert from 'node:assert/strict';
import {readFileSync, mkdirSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';
import {loadOfflineHost} from './browser/offline_host_page.mjs';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const html = read('index.html'), source = read('app.js'), translations = JSON.parse(read('i18n.json')).languages;
const fn = name => {
  const start = new RegExp(`^(?:async )?function ${name}\\(`, 'm').exec(source)?.index;
  assert.ok(start !== undefined, name);
  return source.slice(start, source.indexOf('\n}', start) + 2);
};
const functions = ['setTextContent', 'setElementAttribute', 'setElementTitle', 'applyStaticI18n',
  'clearCatalogToolContent', 'mountCatalogToolFrame',
  'syncDiscoverModeSelection', 'appendSearchResultCoverFallback', 'ensurePendingReviewView', 'pendingReviewPager', 'renderPendingReviewView', 'browseEmptyNode', 'renderSearchResultItems',
  'renderSearchResultPage', 'androidBrowseEnabled', 'androidBrowseFrame', 'openExpandedRequestWorkspace', 'closeExpandedRequestWorkspace',
  'browserFailureMessage', 'ensureBlacklistView', 'renderBlacklistView', 'renderBlacklistItems', 'createBlacklistResultItem', 'renderMaintenanceView'];

async function openReview(browser, viewport, language, native, portrait = false) {
  const page = await browser.newPage({viewport, reducedMotion: 'reduce'});
  const errors = []; page.on('pageerror', error => errors.push(error.message));
  await loadOfflineHost(page, html, read);
  await page.addScriptTag({content: read('result-pagination.js')});
  await page.addScriptTag({content: read('browse-search.js')});
  await page.evaluate(({language, translations, native, width, portrait}) => {
    const byId = id => document.getElementById(id);
    document.documentElement.lang = language;
    document.documentElement.dataset.hostPlatform = native ? 'android' : 'desktop';
    document.documentElement.dataset.hostLayout = portrait ? 'portrait' : 'landscape';
    if (portrait) document.documentElement.dataset.hostPage = 'request';
    document.documentElement.dataset.hostColumns = width >= 1200 ? 'two' : 'compact';
    document.body.classList.add('developer-mode');
    byId('app-shell').dataset.narrowToolLayout = 'overlay';
    window.state = {language, developerMode: true, catalogAdvancedTool: 'review', pendingReviewLoaded: true,
      pendingReviewTotal: 60000, pendingReviewExportCount: 50000,
      pendingReviewItems: Array.from({length: 60}, (_, i) => ({bvid: `BV${String(i).padStart(10, '0')}`, title: `Pending ${i + 1} 日本語 中文 English`}))};
    window.t = (key, params = {}) => (translations[language][key] || key).replace(/\{(\w+)\}/g, (_, key) => String(params[key] ?? ''));
    window.elements = {};
    for (const name of ['appShell', 'hostWorkspaceRegion', 'requestWorkspace', 'requestWorkspaceExpand', 'requestWorkspaceCollapse', 'requestWorkspaceModal',
      'requestWorkspaceModalCard', 'catalogAdvancedView', 'catalogAdvancedBack', 'catalogAdvancedContent']) {
      elements[name] = byId(name === 'requestWorkspace' ? 'host-workspace-request' : name.replace(/[A-Z]/g, c => '-' + c.toLowerCase()));
    }
    for (const panel of document.querySelectorAll('[data-host-workspace-panel]')) { panel.hidden = panel !== elements.requestWorkspace; panel.inert = panel.hidden; }
    for (const panel of document.querySelectorAll('[data-request-panel]')) { panel.hidden = panel.id !== 'request-discover-panel'; panel.inert = panel.hidden; }
    for (const panel of document.querySelectorAll('[data-discover-panel]')) { panel.hidden = true; panel.inert = true; }
    if (portrait) byId('android-request-tabs').append(document.querySelector('.request-subview-tabs'));
    window.normalizeDiscoverMode = value => value || 'categories';
    window.setRequestPanelVisibility = (node, visible) => { node.hidden = !visible; node.inert = !visible; };
    window.syncRequestSessionUserNoticePlacement = window.renderHostWorkspaceSelection = () => {};
    window.setAppMessage = message => { throw Error(message); };
    window.androidBrowsePages = new WeakMap();
    // Keep the test read-only: exercise existing local pagination of a loaded
    // batch, without issuing category/artist transport requests from this fixture.
    window.requestDetailOriginForContainer = () => ({key: 'review'});
    window.androidBrowseOptions = (container, items, emptyText) => ({key: 'review', items, emptyText, total: items.length, limited: true, language});
    window.applyRequestResultSelection = () => {};
    window.developerDeleteSnapshot = item => item;
    window.maintenanceJobDefinitions = [{job: 'monthly-d1-refresh', titleKey: 'maintenance.monthlyTitle', descriptionKey: 'maintenance.monthlyDescription'},
      {job: 'tagger-yomi', titleKey: 'maintenance.taggerYomiTitle', descriptionKey: 'maintenance.taggerYomiDescription'}];
    window.createSearchResultItem = item => {
      const card = document.createElement('article'); card.className = 'search-result-item';
      const cover = document.createElement('div'); cover.className = 'search-result-cover'; cover.textContent = '16:9';
      const title = document.createElement('p'); title.className = 'search-result-title'; title.textContent = item.title;
      const body = document.createElement('div'); body.className = 'search-result-body'; body.append(title);
      card.append(cover, body); return card;
    };
  }, {language, translations, native, width: viewport.width, portrait});
  await page.addScriptTag({content: functions.map(fn).join('\n')});
  await page.evaluate(() => { applyStaticI18n(); syncDiscoverModeSelection(); renderPendingReviewView();
    window.__reviewClicks = [];
    for (const selector of ['[data-pending-review-approve]', '[data-pending-review-reject]']) {
      document.querySelector(selector).addEventListener('click', () => __reviewClicks.push(selector));
    }
  });
  return {page, errors};
}

async function settleLayout(page) {
  await page.evaluate(async () => {
    await Promise.all(document.getAnimations().filter(animation => animation.effect?.getTiming().iterations !== Infinity)
      .map(animation => animation.finished.catch(() => {})));
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
}

async function assertFooter(page, native, label) {
  if (native) await page.waitForFunction(() => Number(document.querySelector('.pending-review-browser .result-pager')?.dataset.pageSize) > 0);
  await settleLayout(page);
  const selectors = ['[data-pending-review-approve]', '[data-pending-review-reject]'];
  assert.deepEqual(await page.evaluate(selectors => selectors.map(selector => document.querySelector(selector).classList.contains('action-destructive')), selectors),
    [false, true], `${label}: only rejecting the page wears the danger color`);
  if (native) selectors.push('.pending-review-browser [data-page-input]', '.pending-review-browser [data-page-action="next"]');
  const geometry = await page.evaluate(({selectors, native}) => {
    const review = document.querySelector('[data-pending-review-view]');
    const owner = review.querySelector('.catalog-tool-scroll');
    const resultViewport = native ? review.querySelector('.result-page-viewport') : owner;
    const bounds = owner.getBoundingClientRect(), actions = review.querySelector('[data-pending-review-approve]').parentElement.getBoundingClientRect();
    const resultBounds = resultViewport.getBoundingClientRect();
    const frame = (state.requestWorkspaceExpansion ? elements.requestWorkspaceModalCard : elements.requestWorkspace).getBoundingClientRect();
    const footer = review.querySelector('.catalog-tool-footer').getBoundingClientRect();
    const pager = review.querySelector('.result-pager');
    const cards = [...review.querySelectorAll('.search-result-item')].map(node => node.getBoundingClientRect());
    const columns = getComputedStyle(review.querySelector('[data-pending-review-results]')).gridTemplateColumns.split(' ').length;
    return {ownerHeight: bounds.height, resultHeight: resultBounds.height, footerAfterContent: actions.top >= bounds.bottom - 1,
      footerInsideFrame: footer.top >= frame.top && footer.bottom <= frame.bottom + 1,
      cards: cards.length, columns, pageSize: Number(pager?.dataset.pageSize),
      rowFits: cards.length && cards[0].height <= resultBounds.height,
      completeRows: cards.every(card => card.bottom <= resultBounds.bottom + 1),
      pagerOutside: !pager || !owner.contains(pager), controls: selectors.map(selector => {
        const node = document.querySelector(selector), r = node.getBoundingClientRect();
        const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
        return {selector, width: r.width, height: r.height, enabled: !node.disabled,
          inside: r.left >= 0 && r.right <= innerWidth + 1 && r.top >= 0 && r.bottom <= innerHeight + 1,
          insideFrame: r.left >= frame.left && r.right <= frame.right + 1 && r.top >= frame.top && r.bottom <= frame.bottom + 1,
          hit: Boolean(hit && node.contains(hit))};
      })};
  }, {selectors, native});
  assert.ok(geometry.ownerHeight > 0, `${label}: result viewport retains space: ${JSON.stringify(geometry)}`);
  assert.ok(geometry.resultHeight > 0, `${label}: measured result page retains nonzero height`);
  assert.equal(geometry.footerAfterContent, true, `${label}: actions remain outside scrolling cards`);
  assert.equal(geometry.footerInsideFrame, true, `${label}: complete footer remains inside the panel card`);
  assert.equal(geometry.pagerOutside, true, `${label}: pagination remains outside scrolling cards`);
  for (const control of geometry.controls) {
    const box = await page.locator(control.selector).boundingBox();
    const minimumHeight = control.selector.includes('data-page-input') ? 32 : 44;
    assert.ok(box && control.inside && control.insideFrame && control.hit && control.enabled && control.width >= 44 && control.height >= minimumHeight, `${label}: ${JSON.stringify(control)}`);
  }
  if (native) {
    assert.equal(geometry.cards, Math.min(60, geometry.pageSize), `${label}: fitted capacity determines the rendered page`);
    assert.equal(geometry.cards % geometry.columns, 0, `${label}: capacity fills complete rows`);
    if (geometry.rowFits) assert.equal(geometry.completeRows, true, `${label}: fitting rows remain complete inside the viewport`);
    else assert.equal(geometry.cards, geometry.columns, `${label}: one short row remains internally scrollable`);
  }
  for (const selector of selectors.slice(0, 2)) await page.locator(selector).click();
  if (native) {
    await page.locator('.pending-review-browser [data-page-action="next"]').click();
    await page.waitForFunction(() => document.querySelector('.pending-review-browser .result-pager').dataset.page === '2');
    const first = page.locator('.pending-review-browser [data-page-action="first"]');
    if (page.viewportSize().width < 375) {
      assert.equal(await first.isVisible(), false, `${label}: the compact pager intentionally hides Home/End targets`);
      const previous = page.locator('.pending-review-browser [data-page-action="previous"]');
      assert.equal(await previous.isEnabled(), true, `${label}: previous remains available on page two`);
      assert.equal(await previous.evaluate(node => {
        const r = node.getBoundingClientRect(), frame = (state.requestWorkspaceExpansion ? elements.requestWorkspaceModalCard : elements.requestWorkspace).getBoundingClientRect();
        return r.top >= frame.top && r.bottom <= frame.bottom + 1 && r.left >= frame.left && r.right <= frame.right + 1
          && node.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
      }), true, `${label}: compact previous receives the hit inside the card`);
      await previous.click();
    } else await first.click();
    await page.waitForFunction(() => document.querySelector('.pending-review-browser .result-pager').dataset.page === '1');
  }
  await page.evaluate(() => { const owner = document.querySelector('.catalog-tool-scroll'); owner.scrollTop = owner.scrollHeight; });
  for (const selector of selectors.slice(0, 2)) assert.equal(await page.locator(selector).evaluate(node => {
    const r = node.getBoundingClientRect();
    return node.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
  }), true, `${label}: footer stays clickable after internal scroll`);
}

async function assertToolEnd(page, tool, label) {
  await settleLayout(page);
  const owner = page.locator('.catalog-tool-scroll');
  await owner.evaluate(node => { node.scrollTop = node.scrollHeight; });
  const selector = tool === 'blacklist' ? '.blacklist-result-item:last-child [data-dev-action="blacklist-release-restore"]'
    : '[data-maintenance-job="tagger-yomi"]';
  const last = page.locator(selector);
  const geometry = await last.evaluate(node => {
    const box = node.getBoundingClientRect(), body = node.closest('.catalog-tool-scroll').getBoundingClientRect();
    return {inside: box.top >= Math.max(0, body.top) && box.bottom <= Math.min(innerHeight, body.bottom) + 1,
      hit: node.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2))};
  });
  assert.ok(await last.boundingBox(), `${label}: last item has a rendered button`);
  assert.equal(geometry.inside, true, `${label}: last item action is inside the scrollport`);
  assert.equal(geometry.hit, true, `${label}: last item action receives the centre hit`);
  await last.click();
  if (tool === 'blacklist') {
    assert.equal(await owner.evaluate(node => node.scrollHeight > node.clientHeight && node.scrollTop > 0), true, `${label}: reaches the end of the long list`);
    const release = page.locator('.blacklist-result-item:last-child [data-dev-action="blacklist-release"]');
    await release.scrollIntoViewIfNeeded();
    assert.ok(await release.boundingBox(), `${label}: plain release has a rendered target`);
    assert.equal(await release.evaluate(node => {
      const r = node.getBoundingClientRect(), body = node.closest('.catalog-tool-scroll').getBoundingClientRect();
      return r.top >= Math.max(0, body.top) && r.bottom <= Math.min(innerHeight, body.bottom) + 1
        && node.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
    }), true, `${label}: plain release stays inside the scrollport and receives the centre hit`);
    await release.click();
    for (const action of ['previous', 'next']) {
      const button = page.locator(`[data-blacklist-${action}]`);
      const box = await button.boundingBox();
      assert.ok(box && box.y >= 0 && box.y + box.height <= page.viewportSize().height + 1, `${label}: server pagination stays visible`);
      assert.equal(await button.evaluate(node => {
        const r = node.getBoundingClientRect(), frame = (state.requestWorkspaceExpansion ? elements.requestWorkspaceModalCard : elements.requestWorkspace).getBoundingClientRect();
        return r.top >= frame.top && r.bottom <= frame.bottom + 1;
      }), true, `${label}: server pagination stays inside the panel card`);
      assert.equal(await button.evaluate(node => {const r=node.getBoundingClientRect();return node.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));}), true);
      await button.click();
    }
  }
}

for (const engine of [chromium, webkit]) test(`${engine.name()} review footer stays reachable in ordinary and expanded wide/narrow/short/portrait Host frames`, {skip: process.platform !== 'linux', timeout: 300000}, async t => {
  const browser = await engine.launch({headless: true}); t.after(() => browser.close());
  for (const native of [false, true]) for (const [width, height, language, portrait] of [[1440, 900, 'zh'], [900, 700, 'en'], [700, 600, 'ja'], [1440, 600, 'en'],
    [390, 844, 'zh', true], [360, 740, 'en', true], [320, 740, 'ja', true]]) {
    const {page, errors} = await openReview(browser, {width, height}, language, native, portrait);
    try {
      for (const expanded of [false, true]) {
        if (expanded) await page.evaluate(() => openExpandedRequestWorkspace());
        await assertFooter(page, native, `${engine.name()} ${width}x${height} ${language} native=${native} expanded=${expanded}`);
        if (process.env.BILIKARA_TEST_SCREENSHOT_DIR) {
          mkdirSync(process.env.BILIKARA_TEST_SCREENSHOT_DIR, {recursive: true});
          await page.screenshot({path: path.join(process.env.BILIKARA_TEST_SCREENSHOT_DIR, `review-footer-${engine.name()}-${width}x${height}-${native}-${expanded}.png`)});
        }
      }
      assert.equal(await page.evaluate(() => __reviewClicks.length), 4);
      for (const tool of ['blacklist', 'maintenance']) {
        await page.evaluate(tool => {
          closeExpandedRequestWorkspace({restoreFocus: false});
          window.__backNode ||= elements.catalogAdvancedBack;
          state.catalogAdvancedTool = tool;
          if (tool === 'blacklist') {
            state.blacklistItems = state.pendingReviewItems; state.blacklistQuery = '';
            state.blacklistOffset = 60; state.blacklistLimit = 60; state.blacklistTotal = 60000; state.blacklistHasMore = true;
            renderBlacklistView();
          } else renderMaintenanceView();
          syncDiscoverModeSelection();
          window.__toolClicks = [];
          for (const button of elements.catalogAdvancedContent.querySelectorAll('button')) button.addEventListener('click', () => __toolClicks.push(button.dataset.devAction || button.dataset.maintenanceJob || button.textContent));
        }, tool);
        for (const expanded of [false, true]) {
          if (expanded) await page.evaluate(() => openExpandedRequestWorkspace());
          await assertToolEnd(page, tool, `${engine.name()} ${tool} ${width}x${height} native=${native} expanded=${expanded}`);
          if (process.env.BILIKARA_TEST_SCREENSHOT_DIR) await page.screenshot({path: path.join(process.env.BILIKARA_TEST_SCREENSHOT_DIR, `${tool}-${engine.name()}-${width}x${height}-${native}-${expanded}.png`)});
        }
        assert.equal(await page.evaluate(() => __toolClicks.length), tool === 'blacklist' ? 8 : 2);
        assert.equal(await page.evaluate(() => elements.catalogAdvancedBack === __backNode && document.querySelectorAll('#catalog-advanced-back').length === 1), true, 'all tools retain the original Back node');
      }
      assert.deepEqual(errors, []);
    } finally { await page.close(); }
  }
});

test('single approval keeps the review page and scroll position, and restores actions on failure', {skip: process.platform !== 'linux'}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  for (const [width, native, language] of [[1200, false, 'zh'], [360, true, 'en'], [320, true, 'ja'], [320, true, 'en']]) {
    const {page, errors} = await openReview(browser, {width,height:800}, language, native, native);
    page.setDefaultTimeout(5000);
    try {
      await page.evaluate(() => {
        state.bilikaraSecret = 'fixture';
        window.searchResultItemByElement = new WeakMap();
        window.searchResultBvid = item => item.bvid;
        window.developerTagResetSnapshot = item => item;
        window.searchResultCoverUrl = window.searchResultStatusLabel = () => '';
        window.BilikaraSongDetail = {formatPlayCount: String};
        window.createSearchResultRatingBadge = () => null;
        window.firstSearchResultValue = (_, keys) => keys[0] === 'played_count' ? 123 : 60;
        window.createSearchResultUrlLine = () => document.createElement('span');
        window.apiCalls = [];
        window.apiPost = (url, body) => {
          apiCalls.push({url,body});
          return new Promise((resolve,reject) => { window.complete = resolve; window.fail = reject; });
        };
      });
      await page.addScriptTag({content:['createSearchResultItem','formatSearchDuration',
        'createDeveloperDeleteButton','createDeveloperTagResetButton','androidBrowseOptions',
        'handleDeveloperTagResetButtonClick','approvePendingReviewEntry','approvePendingReviewItems','removePendingReviewItem'].map(fn).join('\n')});
      await page.evaluate(() => {
        document.addEventListener('click', handleDeveloperTagResetButtonClick);
        const item = state.pendingReviewItems[0];
        if (createSearchResultItem(item).querySelector('[data-dev-action="approve-entry"]')) throw Error('ordinary results have approval');
        state.developerMode = false;
        if (createSearchResultItem(item,{review:true}).querySelector('[data-dev-action="approve-entry"]')) throw Error('approval outside developer mode');
        state.developerMode = true;
        renderPendingReviewView();
      });
      await settleLayout(page);
      if (native) {
        await page.locator('.pending-review-browser [data-page-action="next"]').click();
        await page.waitForFunction(() => document.querySelector('.pending-review-browser .result-pager')?.dataset.page === '2');
      }
      const row = page.locator('.pending-review-browser .search-result-item').nth(native ? 0 : 9);
      const approve = row.locator('[data-dev-action="approve-entry"]');
      await approve.scrollIntoViewIfNeeded();
      const bvid = await approve.getAttribute('data-bvid');
      const box = await row.evaluate(node => {
        const bounds = selector => node.querySelector(selector).getBoundingClientRect();
        const a = bounds('[data-dev-action="approve-entry"]'), d = bounds('[data-dev-action="delete-entry"]');
        const r = bounds('[data-dev-action="reset-tags"]'), stats = bounds('.search-result-cover-stats'), cover = bounds('.search-result-cover');
        return {contained:a.left>=cover.left && r.right<=cover.right, ordered:a.right<=d.left && d.right<=r.left,
          clearStats:a.bottom<=stats.top, heights:[a.height,d.height,r.height],
          labels:[...node.querySelectorAll('.review-cover-actions button')].every(b=>b.scrollWidth<=b.clientWidth+1)};
      });
      assert.deepEqual(box,{contained:true,ordered:true,clearStats:true,heights:[30,30,30],labels:true},`${width}px ${language}`);
      const scroll = () => page.locator(native ? '.pending-review-browser .result-page-viewport' : '.pending-review-browser .catalog-tool-scroll').evaluate(node=>node.scrollTop);
      await approve.click();
      const firstClickTop = await scroll();
      assert.equal(await approve.getAttribute('aria-busy'),'true');
      assert.equal(await approve.innerText(),translations[language]['search.reviewApproving']);
      await approve.dispatchEvent('click');
      for (const action of ['reject','approve','refresh']) assert.ok(await page.locator(`[data-pending-review-${action}]`).isDisabled());
      assert.deepEqual(await page.evaluate(()=>apiCalls.map(({url,body})=>[url,body.bvids,body.refresh])),
        [['/api/admin-review/approve',[bvid],false]]);
      await page.evaluate(()=>fail(Error('Offline fixture')));
      await page.waitForFunction(()=>!state.pendingReviewApproval);
      assert.equal(await page.locator('[data-pending-review-message]').innerText(),'Offline fixture');
      assert.equal(await approve.getAttribute('aria-busy'),null);
      assert.equal(await approve.innerText(),translations[language]['search.reviewApproveOne']);
      assert.ok(await approve.isEnabled());
      const buttons = page.locator('[data-pending-review-results] button[data-dev-action="approve-entry"]');
      const next = await buttons.nth(native ? 1 : 10).getAttribute('data-bvid');
      await approve.press('Enter');
      const top = await scroll();
      await page.evaluate(bvid=>complete({approved_bvids:[bvid]}),bvid);
      await page.waitForFunction(()=>!state.pendingReviewApproval);
      assert.equal(await page.locator(`[data-pending-review-results] [data-bvid="${bvid}"]`).count(),0);
      assert.equal(await page.evaluate(()=>state.pendingReviewItems.length),59);
      assert.equal(await page.evaluate(()=>apiCalls.length),2);
      assert.equal(await page.locator(':focus-visible').getAttribute('data-bvid'),next);
      const after = await scroll();
      assert.ok(Math.abs(after-top)<=1,`review scroll retained at ${width}px: ${firstClickTop}, ${top} -> ${after}`);
      if (native) assert.equal(await page.locator('.pending-review-browser .result-pager').getAttribute('data-page'),'2');
      if (!native) {
        await page.evaluate(() => {
          state.pendingReviewItems = state.pendingReviewItems.slice(0,2);
          renderPendingReviewView();
        });
        const last = page.locator('[data-dev-action="approve-entry"]');
        const previous = await last.first().getAttribute('data-bvid');
        await last.last().press('Space');
        await page.evaluate(()=>complete({approved_bvids:[state.pendingReviewItems.at(-1).bvid]}));
        await page.waitForFunction(()=>!state.pendingReviewApproval);
        assert.equal(await page.locator(':focus-visible').getAttribute('data-bvid'),previous);
        const id = await last.getAttribute('data-bvid');
        await last.press('Enter');
        await page.evaluate(bvid=>complete({approved_bvids:[bvid]}),id);
        await page.waitForFunction(()=>!state.pendingReviewApproval);
        assert.equal(await page.locator('[data-pending-review-results]').innerText(),translations[language]['search.reviewEmpty']);
        assert.ok(await page.locator('[data-pending-review-title]:focus-visible').count());
        assert.equal(await page.evaluate(()=>apiCalls.length),4);
        assert.ok(await page.locator('[data-pending-review-refresh]').isEnabled());
      }
      assert.deepEqual(errors,[]);
    } finally { await page.close(); }
  }
});
