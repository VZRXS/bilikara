import { readSourceText as readFileSync } from './frontend_contract_support.mjs';
// Existing frontend checks transferred to node:test; no Python execution.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import path from 'node:path';
import { root, runNative } from './desktop_construction_support.mjs';
const ROOT = root;
import { contains, sourceIndex, iterableValues, concatenate } from './frontend_contract_support.mjs';
import vm from 'node:vm';

test('manual favorite sharing feedback stays in the source result in all three languages', () => {
  const {languages} = JSON.parse(readFileSync(path.join(ROOT, 'static/i18n.json'), 'utf8'));
  const context = {window:{}};
  vm.runInNewContext(readFileSync(path.join(ROOT, 'static/source-status.js'), 'utf8'), context);
  const show = context.window.BilikaraSourceStatus.showSharingResult;
  for (const locale of ['zh', 'en', 'ja']) {
    const translate = (key, {count}) => languages[locale][key].replace('{count}', count);
    const element = {dataset:{}, textContent:''};
    const result = {skipped_unqualified:3, unqualified_bvids:['private-video']};
    assert.equal(show(element, 'Done.', result, translate), true);
    assert.match(element.textContent, /^Done\. .*3/u);
    assert.equal(element.textContent.includes('private-video'), false);
    for (const count of [0, undefined, -1, '1']) {
      assert.equal(show(element, 'Done.', {skipped_unqualified:count}, translate), false);
      assert.equal(element.textContent, '');
    }
  }
});

test('Remote UID addition uses the specific loading label and preserves pulling and busy guards',()=>{
  const remote=readFileSync(path.join(ROOT,'static/remote.js'),'utf8');
  const start=sourceIndex(remote,'function renderSourcesFollowBrowse() {');
  const end=sourceIndex(remote,'\nasync function loadFollowBrowse(',start);
  const translations=JSON.parse(readFileSync(path.join(ROOT,'static/i18n.json'),'utf8')).languages;
  const attributes=new Map();
  const button={classList:{add(){}},setAttribute:(key,value)=>attributes.set(key,value),removeAttribute:key=>attributes.delete(key)};
  const state={data:{gatcha:{}},followBrowseSelectedUid:'',followBrowseData:{owners:[],items:[]},gatchaUidSaving:false,sourceBusy:false,language:'en'};
  const elements={sourcesFollowGrid:{},sourcesFollowResults:{},sourcesFollowUidInput:{},sourcesAddFollowUidButton:button};
  const context={window:{BilikaraExportGuard:{writeLabel(node,label){node.textContent=label;}}},state,elements,t:key=>translations[state.language][key],
    gatchaTaskBusy:()=>state.sourceBusy,gatchaSourceBusy:()=>state.sourceBusy,
    hideRemoteResultPager(){},renderRemoteGridPages(){},renderSourceCardPage(){},setSourcesFollowBrowseMessage(){},syncRemoteRequestPanelSizeTier(){}};
  vm.runInNewContext(readFileSync(path.join(ROOT,'static/source-status.js'),'utf8')+'\n'+remote.slice(start,end),context);
  for(const [language,adding,pulling] of [['en','Adding…','Fetching…'],['zh','添加中…','拉取中…'],['ja','追加中…','取得中…']]) {
    state.language=language;
    for(const [saving,busy,label] of [[false,false,translations[language]['gatcha.add']],[true,false,adding],[true,true,pulling],[false,true,pulling],[false,false,translations[language]['gatcha.add']]]) {
      Object.assign(state,{gatchaUidSaving:saving,sourceBusy:busy});
      context.renderSourcesFollowBrowse();
      assert.equal(button.textContent,label,`${language}: saving=${saving}, sourceBusy=${busy}`);
      assert.equal(button.disabled,saving||busy);
      assert.equal(elements.sourcesFollowUidInput.disabled,saving||busy);
      assert.equal(attributes.has('aria-busy'),saving||busy);
    }
  }
  assert.equal(translations.en['gatcha.adding'],'Processing…','generic processing labels retain their existing meaning');
});

test('Remote retains a favorite version change while its previous read is pending',()=>{
  const remote=readFileSync(path.join(ROOT,'static/remote.js'),'utf8');
  const start=remote.indexOf('function scheduleFavlistBrowseReloadFromState('),end=remote.indexOf('\nfunction renderSourcesFollowBrowse(',start);
  const reads=[],timers=new Map();let id=0;
  const state={favlistBrowseData:{},favlistBrowseLoading:true,favlistBrowseSelectedFolderId:'42:10',favlistBrowseReloadTimer:null};
  const elements={favlistSearchQuery:{value:'old query'}};
  const window={setTimeout:fn=>{timers.set(++id,fn);return id;},clearTimeout:key=>timers.delete(key)};
  const context={window,state,elements,loadFavlistBrowse:args=>reads.push(JSON.parse(JSON.stringify(args)))};
  vm.runInNewContext(readFileSync(path.join(ROOT,'static/source-status.js'),'utf8')+'\n'+remote.slice(start,end)+'\nthis.schedule=scheduleFavlistBrowseReloadFromState;',context);
  context.schedule({gatcha_favlist_updated_at:1},{gatcha_favlist_updated_at:2});
  context.schedule({gatcha_favlist_updated_at:2},{gatcha_favlist_updated_at:3});
  for(const fn of timers.values())fn();timers.clear();assert.equal(reads.length,0);
  state.favlistBrowseSelectedFolderId='42:11';elements.favlistSearchQuery.value='kept query';
  state.favlistBrowseLoading=false;window.BilikaraSourceStatus.flush('favorites');
  assert.deepEqual(reads,[{folderId:'42:11',query:'kept query',keepQuery:true}]);
  context.schedule({gatcha_favlist_updated_at:3},{gatcha_favlist_updated_at:3});
  assert.equal(reads.length,1,'an unchanged source version does not reload again');
});
async function checked(program, args, cwd) { const result = await runNative(program, args, process.env, 120000, cwd); assert.equal(result.status, 0, result.stdout + result.stderr); return result; }
const SourceStatusFrontendTest = {
async run_client(client, script) {
let handler, result, shared, source, start, sync, readiness = "";
source = readFileSync(path.join(path.join(ROOT, "static"), (String(client) + ".js")), "utf8");
if (client === "app") {
  start = sourceIndex(source, "function sourceBrowseReady(source) {");
  readiness = source.slice(start, sourceIndex(source, "\n}", start) + 2);
}
shared = readFileSync(path.join(path.join(ROOT, "static"), "source-status.js"), "utf8");
start = sourceIndex(source, "function syncGatchaTaskTerminalMessage() {");
sync = source.slice(start, concatenate(sourceIndex(source, `
}
`, start), 2));
start = sourceIndex(source, "elements.refreshGatchaCacheButton?.addEventListener(\"click\"");
handler = source.slice(start, concatenate(sourceIndex(source, `
});`, start), 4));
result = (await runNative("node", ["-e", (`
const assert = require('node:assert/strict');
const window = globalThis;
` + String(shared) + `
const state = { data: {gatcha:{last_status:'idle'}},
  followBrowseData: {query:'kept query'}, favlistBrowseData: {query:'kept query'},
  followBrowseQuery: 'kept query', favlistBrowseQuery: 'kept query',
  followBrowseSelectedUid: '123', favlistBrowseSelectedFolderId:'42',
  followBrowseLoading:false, favlistBrowseLoading:false };
let click, pulls=0, reads=[];
const elements = {refreshGatchaCacheButton:{addEventListener:(_event, fn)=>click=fn}};
const t=key=>key;
const sourceRemovalEditors=new Map();
function localizedGatchaTaskMessage(message) {return message;}
function setGatchaUidMessage() {}
function setGatchaUidInlineMessage() {}
function setGatchaUidLoadingMessage() {}
function gatchaTaskBusy() {return Boolean(state.data.gatcha.busy);}
function gatchaTaskBusyMessage() {return 'busy';}
function loadFollowBrowse(args) {reads.push(['uids',args]);}
function loadFavlistBrowse(args) {reads.push(['favorites',args]);}
function renderGatchaUidFace() {syncGatchaTaskTerminalMessage();}
function renderSourceManagementControls() {syncGatchaTaskTerminalMessage();}
let refreshImpl;
async function refreshGatchaCache() {pulls++;return refreshImpl();}
async function fetchState() { /* same authoritative completion already delivered */ }
` + String(readiness) + `
` + String(sync) + `
` + String(handler) + `
(async()=>{
  syncGatchaTaskTerminalMessage();
  ` + String(script) + `
})().catch(error=>{console.error(error);process.exit(1);});
`)], process.env, 10 * 1000, ROOT));
assert.deepEqual(result.status, 0, result.stderr);
},
async test_completion_before_post_response_survives_clock_skew() {
let client;
for (const client of iterableValues(["app", "remote"])) {
{
(await this.run_client(client, `
let release;
refreshImpl=()=>new Promise(resolve=>release=resolve);
const pending=click();
assert.equal(state.gatchaRefreshSaving,true);
await click();
assert.equal(pulls,1,'Ignore duplicate activation while POST is pending');
state.data.gatcha={busy:false,background_busy:false,last_status:'success',last_updated_at:1};
syncGatchaTaskTerminalMessage();
assert.equal(reads.length,0,'Wait for request guard to settle');
release({started:true});await pending;
assert.equal(state.data.gatcha.last_status,'success','Do not overwrite an early completion');
assert.equal(state.gatchaRefreshSaving,false);
assert.equal(reads.length,2,'Reload both views despite an older Host clock');
assert.equal(reads[0][1].uid,'123');assert.equal(reads[0][1].query,'kept query');
assert.equal(reads[1][1].folderId,'42');
syncGatchaTaskTerminalMessage();
assert.equal(reads.length,2,'Do not reload on every state poll');
`));
}
}
},
async test_failed_completion_queues_behind_initial_browse_and_refreshes_once() {
let client;
for (const client of iterableValues(["app", "remote"])) {
{
(await this.run_client(client, `
state.followBrowseData=null;state.followBrowseLoading=true;
state.favlistBrowseData=null;state.favlistBrowseLoading=true;
state.data.gatcha={last_status:'running',busy:true};
syncGatchaTaskTerminalMessage();
state.data.gatcha={last_status:'failed',busy:false,last_updated_at:1};
syncGatchaTaskTerminalMessage();
assert.equal(reads.length,0);
state.followBrowseLoading=false;state.favlistBrowseLoading=false;
BilikaraSourceStatus.flush('uids');BilikaraSourceStatus.flush('favorites');
assert.equal(reads.length,2,'Even a partial write followed by error invalidates displayed data');
BilikaraSourceStatus.flush('uids');BilikaraSourceStatus.flush('favorites');
assert.equal(reads.length,2);
`));
}
}
},
async test_each_committed_source_refreshes_while_batch_remains_busy() {
let client;
for (const client of iterableValues(["app", "remote"])) {
{
(await this.run_client(client, `
const publish=(uids,favorites)=>{
 state.data.gatcha={last_status:'running',busy:true,last_result:{rebuild:{sources:{generation:5,uids,favorites}}}};
 syncGatchaTaskTerminalMessage();
};
publish(0,0);assert.equal(reads.length,0);
publish(1,0);assert.deepEqual(reads.map(r=>r[0]),['uids']);
publish(1,0);assert.equal(reads.length,1,'No reload for a duplicate snapshot');
publish(2,0);assert.equal(reads.length,2,'Second UP updates before batch completion');
publish(2,1);assert.equal(reads.at(-1)[0],'favorites');
assert.equal(state.data.gatcha.busy,true);
state.followBrowseLoading=true;publish(3,1);publish(4,1);
assert.equal(reads.length,3,'Wait for an ongoing read');
state.followBrowseLoading=false;BilikaraSourceStatus.flush('uids');
assert.equal(reads.length,4,'Coalesce concurrent commits into one fresh read');
`));
}
}
},
async test_queued_completion_is_not_lost_when_next_job_already_started() {
let client;
for (const client of iterableValues(["app", "remote"])) {
{
(await this.run_client(client, `
state.data.gatcha={busy:true,last_status:'running',source_queue:{completed:{uids:1,favorites:0}}};
syncGatchaTaskTerminalMessage();
assert.deepEqual(reads.map(r=>r[0]),['uids']);
syncGatchaTaskTerminalMessage();assert.equal(reads.length,1);
const task={last_status:'running',background_busy:true,last_result:{rebuild:{
 current_uid:'2',phase:'uid',pending_uids:['3'],failed_uids:['1']}}};
assert.equal(BilikaraSourceStatus.sourceState(task,{uid:'1'}),'failed');
assert.equal(BilikaraSourceStatus.sourceState(task,{uid:'2'}),'running');
assert.equal(BilikaraSourceStatus.sourceState(task,{uid:'3'}),'queued');
task.source_queue={pending:[{uid:'7',folder_ids:['42']}]};
assert.equal(BilikaraSourceStatus.sourceState(task,{folderId:'7:42'}),'queued');
assert.equal(BilikaraSourceStatus.sourceState(task,{folderId:'8:42'}),'');
`));
}
}
},
async test_folder_titles_are_sent_only_to_capable_hosts() {
let checkedFunction, client, result, script, source, start;
for (const client of iterableValues(["app", "remote"])) {
source = readFileSync(path.join(path.join(ROOT, "static"), (String(client) + ".js")), "utf8");
start = sourceIndex(source, "async function pullGatchaFavlist(");
checkedFunction = source.slice(start, concatenate(sourceIndex(source, `
}
`, start), 2));
script = concatenate(concatenate(`
const assert = require('node:assert/strict');
const state = {data:{capabilities:{source_queue:true}}};
const apiPost = async (_path, body) => body;
`, checkedFunction), `
(async () => {
 const folders = [{id:'42',title:'🎤 收藏'}, {id:'43',title:'Unselected'}];
 const legacy = await pullGatchaFavlist('7',['42'],folders);
 assert.equal(Object.hasOwn(legacy,'folder_titles'),false);
 state.data.capabilities.source_queue_titles=true;
 const current = await pullGatchaFavlist('7',['42'],folders);
 assert.deepEqual(current.folder_titles, {'42':'🎤 收藏'});
 assert.deepEqual(current.folder_ids, ['42']);
 assert.equal(current.queue,true);
})().catch(error=>{console.error(error);process.exitCode=1});
`);
result = (await runNative("node", ["-e", script], process.env, 10 * 1000, ROOT));
assert.deepEqual(result.status, 0, result.stderr);
}
},
async test_queued_sources_are_placeholders_until_the_library_lists_them() {
let client, result, shared, source;
shared = readFileSync(path.join(path.join(ROOT, "static"), "source-status.js"), "utf8");
result = (await runNative("node", ["-e", (`
const assert = require('node:assert/strict');
const window = globalThis;
` + String(shared) + `
const status = BilikaraSourceStatus;
status.rememberSource({uid:'7', title:'Seven'});
status.rememberSource({folderId:'9:77', title:'Weekend'});
const task = {source_queue:{
  active:{uid:'7', folder_ids:null},
  pending:[{uid:'8', folder_ids:null}, {uid:'7', folder_ids:null}, {uid:'9', folder_ids:['77', '78']}],
  failed:[{uid:'10', folder_ids:null}],
}};
// Waiting and running UPs appear once; listed or failed sources do not.
assert.deepEqual(status.queuedSources(task, 'uids', []),
  [{placeholder:true, uid:'7', name:'Seven'}, {placeholder:true, uid:'8', name:''}]);
assert.deepEqual(status.queuedSources(task, 'uids', ['8']), [{placeholder:true, uid:'7', name:'Seven'}]);
// Folder jobs use plain ids; browse cards use "uid:folder".
assert.deepEqual(status.queuedSources(task, 'favorites', ['9:78']),
  [{placeholder:true, uid:'9', id:'9:77', folder_id:'77', title:'Weekend'}]);
assert.deepEqual(status.queuedSources(task, 'favorites', ['77', '78']), []);
// A second browser has no local remembered title; shared queue metadata wins.
task.source_queue.pending[2].folder_titles = {'77':'Shared folder name', '78':'別の收藏夹'};
assert.equal(status.queuedSources(task, 'favorites', [])[0].title, 'Shared folder name');
assert.equal(status.queuedSources(task, 'favorites', [])[1].title, '別の收藏夹');
assert.equal(status.sourceState(task, {uid:'7'}), 'running');
assert.equal(status.sourceState(task, {uid:'8'}), 'queued');
assert.equal(status.sourceState(task, {folderId:'9:77'}), 'queued');
assert.deepEqual(status.queuedSources({}, 'uids', []), []);
assert.deepEqual(status.queuedSources({source_queue:{active:null, pending:[]}}, 'favorites', []), []);
`)], process.env, 10 * 1000, ROOT));
assert.deepEqual(result.status, 0, result.stderr);
for (const client of iterableValues(["app", "remote"])) {
{
source = readFileSync(path.join(path.join(ROOT, "static"), (String(client) + ".js")), "utf8");
assert.ok(contains("queuedSources?.(state.data?.gatcha, \"uids\"", source));
assert.ok(contains("queuedSources?.(state.data?.gatcha, \"favorites\"", source));
assert.ok(contains("rememberSource(", source));
assert.ok(contains("source-card-placeholder", source));
}
}
}
};
test("SourceStatusFrontendTest.test_completion_before_post_response_survives_clock_skew", async () => { const instance = Object.create(SourceStatusFrontendTest); await instance.test_completion_before_post_response_survives_clock_skew(); });
test("SourceStatusFrontendTest.test_failed_completion_queues_behind_initial_browse_and_refreshes_once", async () => { const instance = Object.create(SourceStatusFrontendTest); await instance.test_failed_completion_queues_behind_initial_browse_and_refreshes_once(); });
test("SourceStatusFrontendTest.test_each_committed_source_refreshes_while_batch_remains_busy", async () => { const instance = Object.create(SourceStatusFrontendTest); await instance.test_each_committed_source_refreshes_while_batch_remains_busy(); });
test("SourceStatusFrontendTest.test_queued_completion_is_not_lost_when_next_job_already_started", async () => { const instance = Object.create(SourceStatusFrontendTest); await instance.test_queued_completion_is_not_lost_when_next_job_already_started(); });
test("SourceStatusFrontendTest.test_folder_titles_are_sent_only_to_capable_hosts", async () => { const instance = Object.create(SourceStatusFrontendTest); await instance.test_folder_titles_are_sent_only_to_capable_hosts(); });
test("SourceStatusFrontendTest.test_queued_sources_are_placeholders_until_the_library_lists_them", async () => { const instance = Object.create(SourceStatusFrontendTest); await instance.test_queued_sources_are_placeholders_until_the_library_lists_them(); });

test("source edits refresh Host and Remote without replacing an active pull's status", async () => {
  const instance=Object.create(SourceStatusFrontendTest);
  for(const client of ["app","remote"]) await instance.run_client(client, `
    const base={busy:true,background_busy:true,last_status:'running',last_result:{rebuild:{sources:{generation:1,uids:0,favorites:0}}}};
    const publish=(uids,favorites)=>{ state.data.gatcha={...base,source_edit_revisions:{uids,favorites}};syncGatchaTaskTerminalMessage(); };
    publish(0,0); assert.equal(reads.length,0);
    publish(1,0); assert.deepEqual(reads.map(r=>r[0]),['uids']);
    publish(1,0); assert.equal(reads.length,1);
    state.favlistBrowseLoading=true; publish(1,1); publish(1,2);
    assert.equal(reads.length,1);
    state.favlistBrowseLoading=false; BilikaraSourceStatus.flush('favorites');
    assert.deepEqual(reads.map(r=>r[0]),['uids','favorites']);
    assert.equal(state.data.gatcha.last_status,'running');
  `);
});

test('Host pull completion coalesces while a source gesture owns capture',async()=>{
  const instance=Object.create(SourceStatusFrontendTest);
  await instance.run_client('app', `
    const editor={interacting:true,pending:false};sourceRemovalEditors.set('uid',editor);
    for(const uids of [1,2,3]){
      state.data.gatcha={busy:true,source_queue:{completed:{uids}}};syncGatchaTaskTerminalMessage();
    }
    assert.equal(reads.length,0);
    editor.interacting=false;BilikaraSourceStatus.flush('uids');
    assert.deepEqual(reads.map(r=>r[0]),['uids']);
    syncGatchaTaskTerminalMessage();assert.equal(reads.length,1);
  `);
});

test('a source result that repeats the previous one is announced again', () => {
  for (const [client, inline] of [['app', 'function setGatchaUidInlineMessage'], ['remote', '']]) {
    const source = readFileSync(path.join(ROOT, `static/${client}.js`), 'utf8');
    const body = name => source.match(new RegExp(`${name}\\([\\s\\S]*?\\n}\\n`))[0];
    const said = [], context = {state: {}, elements: {}, setAppMessage: (...message) => said.push(message)};
    vm.runInNewContext((inline ? body(inline) : '') + body('function setGatchaUidMessage'), context);
    for (let edit = 0; edit < 2; edit++) context.setGatchaUidMessage('Removed', false);
    assert.deepEqual(said, [['Removed', false], ['Removed', false]], client);
  }
});
