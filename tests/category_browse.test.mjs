// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import assert from 'node:assert/strict';
import test from 'node:test';
import {createContext, runInContext} from 'node:vm';
import {readSourceText, sourceIndex} from './frontend_contract_support.mjs';

const read = file => readSourceText(new URL('../' + file, import.meta.url));
const definitions = JSON.parse(read('static/catalog-categories.json'));
const languages = JSON.parse(read('static/i18n.json')).languages;

// Exercise the actual category loader, request grouping, empty state and pager
// without starting a Host or contacting the catalog.
async function client(file) {
  const host = file === 'app.js';
  const source = read('static/' + file);
  const requests = [];
  const messages = [];
  const state = {categoryBrowseSeq: 0, categoryBrowseScrollPositions: {}, language: 'zh'};
  const results = {hasAttribute: () => false};
  const view = {querySelector: selector => selector === '[data-category-browse-results]' ? results : null};
  const request = async path => {
    requests.push(new URL(path, 'https://local.test').searchParams);
    return Response.json(ctx.reply, {status: ctx.status});
  };
  const render = (container, items, text) => {
    ctx.empty = ctx.window.BilikaraBrowseSearch.empty(text, ctx.t);
    pager.update(ctx[options](container, items, text));
  };
  const options = host ? 'androidBrowseOptions' : 'remoteResultPaginationOptions';
  const ctx = createContext({
    window: {}, state, URLSearchParams, fetch: request, fetchHostApi: request,
    status: 200, reply: {ok: true, data: {items: [], has_more: false, matched_count: 0}},
    clientHeaders: () => ({}), localizedApiMessage: text => text, t: key => languages[state.language][key] || key,
    setAppMessage: text => messages.push(text), restoreRequestScrollPosition() {}, syncRemoteRequestPanelSizeTier() {},
    document: {documentElement: {dataset: {}}, createElement: () => ({
      dataset: {}, classList: {add() {}}, children: [], append(child) { this.children.push(child); },
    })},
    CATEGORY_BROWSE_IMAGE_URLS: [], categoryBrowseImageUrls: [], CATEGORY_BROWSE_PAGE_SIZE: 100, d1BrowseItemLimit: 18,
    ensureCategoryBrowseView: () => view, requestDetailOriginForContainer: () => ({key: 'categories'}),
    requestDetailOwnerForContainer: () => 'categories', renderDiscoverResultItems: render, renderSearchResultItems: render,
  });
  for (const asset of ['catalog-categories.js', 'browse-search.js', 'result-pagination.js']) {
    runInContext(read('static/' + asset), ctx, {filename: asset});
  }
  const pager = new ctx.window.BilikaraResultPager.Pages();
  await ctx.window.BilikaraCatalogCategories.load(async () => Response.json(definitions));
  const functions = ['categoryBrowseIdForName', 'categoryBrowseDefinitions', 'selectedCategoryBrowseDefinition',
    'uniqueD1BrowseTags', 'categoryBrowseUsesFullFieldSearch', 'fetchD1CategoryBrowse', options,
    'renderCategoryBrowseView', 'loadCategoryBrowse', host ? 'mergeCategoryBrowseItems' : 'mergeBrowseItems'];
  if (host) functions.push('maybeLoadMoreCategoryBrowse');
  for (const name of functions) {
    const start = sourceIndex(source, 'function ' + name + '(');
    runInContext(source.slice(source.lastIndexOf('\n', start) + 1, sourceIndex(source, '\n}', start) + 2), ctx, {filename: file});
  }
  return {ctx, state, requests, messages};
}

for (const file of ['app.js', 'remote.js']) {
  test(file + ' sends every bundled category within each Host and public Remote tag limit', async () => {
    const {ctx, requests} = await client(file);
    const protocol = read('rust/src/internet_remote_protocol.rs');
    const limit = Number(protocol.match(/const MAX_BROWSE_TAGS: usize = (\d+);/)?.[1]);
    assert.equal(limit, 24);
    assert.ok(read('rust-runtime/src/shared_catalog/read.rs').includes('target.len() >= bilikara_rust::MAX_BROWSE_TAGS'),
      'Host and public Remote must enforce the same per-group limit');
    const categories = ctx.categoryBrowseDefinitions();
    assert.equal(categories.length, definitions.categories.length);
    for (const {key, tags} of definitions.categories) {
      const category = categories.find(entry => entry.key === key);
      assert.ok(category, key);
      await ctx.fetchD1CategoryBrowse({tags: category.tags});
      const params = requests.at(-1);
      const groups = ['tag', 'tag45'].map(name => {
        const values = params.getAll(name).flatMap(value => value.split(','));
        assert.ok(values.length <= limit, `${key} sends ${values.length} ${name} values, maximum ${limit}`);
        return values;
      });
      assert.deepEqual(groups.flat().sort(), [...tags].sort(), `${key} must send every configured tag intact`);
      if (key === 'gameAdapted') assert.deepEqual(groups.map(group => group.length), [12, 1]);
      if (key === 'longRunning') assert.deepEqual(groups.map(group => group.length), [21, 0]);
    }
  });

  test(file + ' keeps a category search within what the Host and the public Remote take', async () => {
    const {ctx, requests} = await client(file);
    // Both sides count Unicode characters; the smaller limit holds everywhere.
    const publicLimit = Number(read('rust/src/internet_remote_protocol.rs').match(/const MAX_BROWSE_FILTER_CHARS: usize = (\d+);/)?.[1]);
    const hostLimit = Number(read('rust-runtime/src/shared_catalog/read.rs').match(/keyword\.chars\(\)\.count\(\) > (\d+)/)?.[1]);
    const limit = Math.min(publicLimit, hostLimit), family = '👨‍👩‍👧', count = text => Array.from(text).length;
    assert.ok(limit > 0);
    for (const [typed, sent] of [['  夜 に  ', '夜 に'], ['🎤'.repeat(limit), '🎤'.repeat(limit)], ['🎤'.repeat(limit + 30), '🎤'.repeat(limit)],
      ['歌'.repeat(limit - 2) + family + '歌', '歌'.repeat(limit - 2)], ['歌'.repeat(limit - 1) + ' 歌歌', '歌'.repeat(limit - 1)]]) {
      await ctx.loadCategoryBrowse({categoryId: 'longRunning', query: typed});
      assert.equal(requests.at(-1).get('q'), sent);
      assert.equal(ctx.state.categoryBrowseQuery, sent);
      assert.ok(count(sent) <= limit && new TextEncoder().encode(sent).length <= 400);
    }
  });

  test(file + ' stops refused category reads but keeps a retry for transient failures', async () => {
    const {ctx, state, requests, messages} = await client(file);
    for (const [status, code] of [[400, 'catalog_parameters'], [400, 'catalog_invalid_request'],
      [502, 'catalog_invalid_request'], [502, 'invalid_internet_remote_request'], [400, 'catalog_category_limit']]) {
      const key = code === 'catalog_category_limit' ? 'search.categoryHostLimit' : 'search.categoryUnsupported';
      ctx.status = status;
      ctx.reply = {ok: false, code, error: '共享曲库暂时不可用'};
      const before = requests.length;
      await ctx.loadCategoryBrowse({categoryId: 'longRunning'});
      ctx.renderCategoryBrowseView();
      ctx.maybeLoadMoreCategoryBrowse?.({scrollHeight: 200, scrollTop: 0, clientHeight: 200});
      await new Promise(resolve => setImmediate(resolve));
      assert.equal(requests.length, before + 1);
      assert.equal(state.categoryBrowseHasMore, false);
      assert.equal(messages.at(-1), languages.zh[key]);
      for (const [language, copy] of Object.entries(languages)) {
        state.language = language;
        ctx.renderCategoryBrowseView();
        assert.ok(copy[key]);
        assert.notEqual(copy[key], copy['search.loadFailed']);
        assert.equal(ctx.empty.textContent, copy[key]);
        assert.equal(ctx.empty.children.length, 0);
      }
      state.language = 'zh';
    }
    ctx.status = 503;
    ctx.reply = {ok: false, code: 'catalog_unavailable', error: 'offline'};
    await ctx.loadCategoryBrowse({categoryId: 'gameAdapted'});
    assert.equal(ctx.empty.textContent, languages.zh['search.loadFailed']);
    assert.equal(ctx.empty.children[0].dataset.browseRetry, '');
    ctx.status = 200;
    ctx.reply = {ok: true, data: {items: [], matched_count: 0, has_more: false}};
    await ctx.loadCategoryBrowse();
    assert.equal(ctx.empty.textContent, languages.zh['search.sharedNoResults']);
  });
}
