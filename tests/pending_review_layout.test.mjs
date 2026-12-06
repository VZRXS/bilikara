import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8');
test('advanced frame sizing covers every catalog tool and is released when closing tools', () => {
  const source = read('app.js');
  const sync = source.slice(source.indexOf('function syncDiscoverModeSelection()'), source.indexOf('function syncSourcesModeSelection()'));
  const selections = [];
  const frames = ['catalogAdvancedView', 'requestWorkspace', 'hostWorkspaceRegion'];
  const elements = Object.fromEntries(frames.map(name => [name, {classList: {toggle: (...args) => selections.push([name, ...args])}}]));
  const context = vm.createContext({state: {}, elements,
    normalizeDiscoverMode: () => 'categories', setRequestPanelVisibility() {}, syncRequestSessionUserNoticePlacement() {}, renderCategoryBrowseView() {}});
  vm.runInContext(sync, context);
  for (const tool of ['review', 'blacklist', 'maintenance', '']) {
    context.state.catalogAdvancedTool = tool;
    context.syncDiscoverModeSelection();
    assert.deepEqual(selections.slice(-3), frames.map(name => [name, 'has-catalog-tool', Boolean(tool)]));
  }
});

test('review gives remaining space to the result scroller and keeps actions and existing pagination outside it', () => {
  const css = read('ui-surfaces.css');
  const rule = selector => {
    const start = css.indexOf(selector + ' {');
    assert.ok(start >= 0, selector);
    return css.slice(start, css.indexOf('}', start));
  };
  assert.match(rule(':root .catalog-advanced-view.has-catalog-tool'), /display: flex;[\s\S]*flex-direction: column;[\s\S]*overflow: hidden;/);
  assert.match(rule(':root .catalog-advanced-view.has-catalog-tool'), /flex: 1 1 0;/);
  assert.match(rule(':root #host-workspace-request.has-catalog-tool #request-discover-panel'), /display: flex;[\s\S]*flex-direction: column;/);
  assert.match(rule(':root #host-workspace-request.has-catalog-tool #request-discover-panel > :not(.catalog-advanced-view)'), /flex: 0 0 auto;/);
  const content = rule(':root .catalog-advanced-view.has-catalog-tool > #catalog-advanced-content');
  for (const declaration of ['display: flex;', 'flex: 1 1 0;', 'min-height: 0;', 'overflow: hidden;']) assert.ok(content.includes(declaration));
  assert.match(rule(':root .catalog-tool-frame'), /flex: 1 1 0;/);
  assert.match(rule(':root[data-host-columns="compact"] .app-shell[data-active-workspace="request"] .host-workspace-region.has-catalog-tool'), /height: 100%;/);
  assert.match(rule(':root .catalog-tool-scroll'), /overflow-y: auto;/);
  assert.match(rule(':root .catalog-tool-scroll'), /scrollbar-gutter: auto;/);
  assert.match(rule(':root .catalog-tool-scroll > .android-result-frame'), /flex: 1 0 0;[\s\S]*min-height: var\(--result-page-min-block-size, 1px\);/);
  assert.match(rule(':root #catalog-advanced-content .android-result-frame > .result-page-viewport'), /min-height: 0;/);
  assert.match(rule(':root .catalog-tool-footer'), /flex: 0 0 auto;/);
  const app = read('app.js');
  const markup = app.slice(app.indexOf('function ensurePendingReviewView()'), app.indexOf('function renderPendingReviewView('));
  assert.match(markup, /data-pending-review-results><\/div>[\s\S]*data-pending-review-message[\s\S]*class="pending-review-actions"/);
  assert.equal((app.match(/mountCatalogToolFrame\(view, restoreBackFocus\);/g) || []).length, 3, 'review, blacklist and maintenance share the same body/footer mount');
  assert.match(app, /footer: toolFooter \|\| frame, fit:true/);
  assert.match(read('result-pagination.css'), /\.host-result-pager\s*{\s*flex: 0 0 var\(--host-result-pager-block-size\);/);
  assert.match(read('host-layout.css'), /#host-workspace-request\.has-catalog-tool\s*{\s*--result-page-panel-scroll-candidate: 0;/);
});

test('approving the final cached item uses one mutation and leaves the next snapshot to refresh', async () => {
  const app = read('app.js');
  const bvid = 'BV1tPC2BEEjq';
  const state = {developerMode:true, bilikaraSecret:'fixture', pendingReviewItems:[{bvid}],
    pendingReviewLoaded:true, pendingReviewTotal:21};
  const calls = [];
  const context = vm.createContext({state, elements:{}, searchResultBvid:item=>item.bvid, t:key=>key,
    renderPendingReviewView(){}, apiPost:async (url, body)=>{
      calls.push([url, body.bvids, body.refresh]);
      return {approved_bvids:[bvid]};
    }});
  for (const name of ['approvePendingReviewEntry','approvePendingReviewItems','removePendingReviewItem']) {
    const start = app.indexOf(`function ${name}(`);
    const asyncPrefix = app.slice(start-6,start)==='async ' ? 'async ' : '';
    vm.runInContext(asyncPrefix + app.slice(start,app.indexOf('\n}',start)+2),context);
  }
  const button = {dataset:{bvid},disabled:false,removeAttribute(){}};
  await context.approvePendingReviewEntry(button);
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [['/api/admin-review/approve',[bvid],false]]);
  assert.equal(state.pendingReviewItems.length,0);
  assert.equal(state.pendingReviewTotal,20);
  assert.equal(state.pendingReviewLoaded,false);
  assert.equal(state.pendingReviewError,'');
  await context.approvePendingReviewItems([bvid]);
  assert.equal(calls[1][2],true);
});
