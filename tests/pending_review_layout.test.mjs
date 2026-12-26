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

test('approving the final cached item uses one mutation and retains the session snapshot', async () => {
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
  assert.equal(state.pendingReviewLoaded,true);
  assert.equal(state.pendingReviewError,'');
  await context.approvePendingReviewItems([bvid]);
  assert.equal(calls[1][2],false);
});

test('one authorized Host review session reuses its snapshot across mutations, revisits and batch navigation', async () => {
  const source = read('app.js').replace(/\r\n/g,'\n');
  const rows = Array.from({length:43}, (_,i) => ({bvid:'BV' + String(i+1).padStart(10,'0')}));
  const messages = [], approvals = [], rejects = [], reads = [];
  let snapshots = 0, failing = '';
  const state = {developerMode:true, bilikaraSecret:'fixture', pendingReviewSeq:0, pendingReviewItems:[]};
  const ctx = vm.createContext({state, elements:{}, androidBrowseEnabled:()=>false, searchResultBvid:item=>item.bvid,
    t:(key, params)=>JSON.stringify([key,params]), renderPendingReviewView(){},
    setAppMessage:msg=>messages.push(JSON.parse(msg)), selectedRequesterName:()=>'tester',
    apiPost:async (path, body) => {
      if (path.endsWith('/approve')) {
        assert.equal(body.refresh,false);
        if (failing === 'mutation') throw Error('mutation failed');
        approvals.push([...body.bvids]);
        return {approved_bvids:body.bvids.slice(1),updated:body.bvids.length - 2};
      }
      if (path.endsWith('/reject')) {
        rejects.push(body.bvid);
        return {found:body.bvid !== rows[21].bvid};
      }
      assert.equal(path,'/api/admin-review/pending');
      if (!body.keys) {
        snapshots++;
        if (failing === 'snapshot') throw Error('snapshot failed');
        return {items:rows.slice(0,20),remaining_keys:rows.slice(20).map(row=>row.bvid),total_pending:43,export_count:65000};
      }
      reads.push([...body.keys]);
      if (failing === 'records') throw Error('records failed');
      return {items:rows.filter(row=>body.keys.includes(row.bvid) && row !== rows[20])};
    }});
  for (const name of ['fetchPendingReviewItems','approvePendingReviewItems','loadPendingReviewItems',
    'changePendingReviewPage','pendingReviewPageItems','approvePendingReviewVisibleItems','rejectPendingReviewPage','rejectPendingReviewEntry','removePendingReviewItem']) {
    const start = new RegExp('^(async )?function '+name+'\\(','m').exec(source).index;
    vm.runInContext(source.slice(start,source.indexOf('\n}',start)+2),ctx);
  }
  await Promise.all([ctx.loadPendingReviewItems(),ctx.loadPendingReviewItems()]);
  await ctx.loadPendingReviewItems();
  failing = 'mutation';
  await ctx.approvePendingReviewVisibleItems();
  assert.equal(state.pendingReviewError,'mutation failed');
  assert.equal(state.pendingReviewItems.length,20);
  failing = '';
  await ctx.approvePendingReviewVisibleItems();
  assert.equal(approvals.length,1);
  assert.deepEqual(JSON.parse(state.pendingReviewMessage),['search.reviewApproved',{count:18,skipped:2}]);
  assert.equal(state.pendingReviewItems.length,0);
  await ctx.loadPendingReviewItems();
  failing = 'records';
  await ctx.changePendingReviewPage(1);
  assert.equal(state.pendingReviewPage,0);
  assert.equal(state.pendingReviewError,'records failed');
  failing = '';
  await ctx.changePendingReviewPage(1);
  assert.equal(state.pendingReviewItems.length,19);
  assert.deepEqual(JSON.parse(state.pendingReviewMessage),['search.reviewSkipped',{skipped:1}]);
  await ctx.rejectPendingReviewPage({items:[...state.pendingReviewItems]});
  assert.equal(rejects.length,19);
  assert.deepEqual(messages.at(-1),['search.reviewRejected',{count:18,skipped:1}]);
  await ctx.changePendingReviewPage(1);
  await ctx.changePendingReviewPage(-1);
  assert.equal(state.pendingReviewItems.length,0);
  await ctx.changePendingReviewPage(1);
  assert.equal(reads.length,3,'two unique record batches and one failed attempt');
  assert.equal(state.pendingReviewTotal,3);
  assert.equal(snapshots,1);
  failing = 'snapshot';
  await ctx.loadPendingReviewItems({force:true});
  assert.equal(state.pendingReviewError,'snapshot failed');
  assert.equal(state.pendingReviewItems.length,3,'failed refresh preserves visible batch');
  await ctx.loadPendingReviewItems();
  assert.equal(snapshots,2);
  failing = '';
  await ctx.loadPendingReviewItems({force:true});
  assert.equal(snapshots,3);
  assert.equal(state.pendingReviewPage,0);
  assert.equal(state.pendingReviewItems.length,20);
});
