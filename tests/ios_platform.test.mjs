import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync, readdirSync} from 'node:fs';
import {webcrypto} from 'node:crypto';
import vm from 'node:vm';

const source = readFileSync(new URL('../static/ios-platform.js', import.meta.url), 'utf8');
function fixture({url = 'http://127.0.0.1:12345/', frame = false, nativeFailure = false,http=false} = {}) {
  const sent = [], controls = [], timers = new Map(), timerDelays = new Map(), events = new EventTarget(), document = new EventTarget();
  document.visibilityState = 'visible';
  let next = 0;
  const context = vm.createContext({URL, Uint8Array, crypto: webcrypto, Event, CustomEvent,
    Response,AbortController,DOMException,TextEncoder,innerWidth:400,innerHeight:800,
    location: new URL(url), document, setTimeout(fn, delay) {const id = ++next; timers.set(id, fn); timerDelays.set(id, delay); return id;},
    clearTimeout(id) {timers.delete(id); timerDelays.delete(id);}, addEventListener: events.addEventListener.bind(events),
    dispatchEvent: events.dispatchEvent.bind(events), webkit: {messageHandlers: {bilikaraPlatform: {postMessage(value) {
      if (nativeFailure) throw new Error('private credential payload');
      const request = JSON.parse(value);
      (['document', 'retire'].includes(request.action) ? controls : sent).push(request);
    }}}}});
  vm.runInContext(`globalThis.top = ${frame ? '{}' : 'globalThis'};`, context);
  vm.runInContext(source.replace('"__BILIKARA_IOS_ORIGIN__"', '"http://127.0.0.1:12345"').replace('"__BILIKARA_IOS_HTTP__"',JSON.stringify(http?'enabled':'disabled')), context);
  return {context, api: context.BilikaraIosPlatform, sent, controls, timers, timerDelays, events, document,
    reply(request, changes = {}) {context.BilikaraIosPlatform._receive({...request, ok: true, data: {opened: true}, ...changes});}};
}

test('native edge input is document-bound, bounded and retired with the page', () => {
  const page = fixture(), received = [];
  page.events.addEventListener('bilikara:ios-back', event => received.push(event.detail));
  const data = {document_id: page.controls[0].document_id, phase: 'changed', progress: .25, velocity: 20};
  for (const changes of [{document_id:'b'.repeat(32)}, {phase:'commit'}, {progress:NaN}, {progress:2}, {velocity:10001}]) {
    page.api._backGesture({...data,...changes});
  }
  assert.equal(received.length, 0);
  page.api._backGesture(data);
  assert.equal(received[0].progress, .25);
  page.events.dispatchEvent(new Event('pagehide'));
  page.api._backGesture({...data,phase:'ended'});
  assert.equal(received.length, 1);
});

test('iOS adapter is absent on Remote/iframe/external/wrong-port/startup pages', () => {
  for (const url of ['http://127.0.0.1:12345/remote', 'http://127.0.0.1:12345/controller.html',
    'http://127.0.0.1:12346/', 'http://localhost:12345/', 'https://account.bilibili.com/login',
    'tauri://localhost/ios-startup.html', 'http://127.0.0.1:12345/?redirect=1']) {
    const page = fixture({url}); assert.equal(page.api, undefined, url); assert.equal(page.sent.length, 0);
  }
  assert.equal(fixture({frame: true}).api, undefined);
});

test('login request uses a bounded document identity and only an actual opened reply succeeds', async () => {
  const page = fixture(); let finished = false;
  const opening = page.api.openLoginLink('https://account.bilibili.com/login').then(() => {finished = true;});
  assert.equal(page.sent.length, 1);
  const message = page.sent[0];
  assert.equal(message.action, 'open-bilibili-login');
  assert.equal(message.schema_version, 1);
  assert.match(message.document_id, /^[a-f0-9]{32}$/);
  assert.equal(message.id, 1);
  page.reply(message, {document_id: 'b'.repeat(32)}); await Promise.resolve(); assert.equal(finished, false);
  page.reply(message, {id: 2}); await Promise.resolve(); assert.equal(finished, false);
  page.reply(message); await opening;
  assert.equal(page.timers.size, 0);
  const failed = page.api.openLoginLink('https://passport.bilibili.com/');
  page.reply(page.sent.at(-1), {data: {opened: false}});
  await assert.rejects(failed, /ios_platform_failed/);
});

test('timeouts and page retirement release guards and late replies cannot resolve another document', async () => {
  const page = fixture(); const opening = page.api.openLoginLink('https://account.bilibili.com/');
  const request = page.sent[0];
  page.timers.values().next().value();
  await assert.rejects(opening, /timeout/);
  assert.equal(page.sent.at(-1).action, 'cancel');
  page.reply(request);
  const pending = page.api.openLoginLink('https://account.bilibili.com/');
  page.events.dispatchEvent(new Event('pagehide'));
  await assert.rejects(pending, /retired/);
  await assert.rejects(page.api.openLoginLink('https://account.bilibili.com/'), /busy/);
  assert.equal(page.sent.filter(item => item.action === 'cancel').length, 2);
  const other = fixture(); const newRequest = other.api.openLoginLink('https://account.bilibili.com/');
  other.reply(request); other.reply(other.sent[0]); await newRequest;
});

test('release-page opener waits for the native result and rejects a stale document reply', async () => {
  const page=fixture();
  const url='https://github.com/VZRXS/bilikara/releases/tag/v0.9.1';
  let finished=false;
  const opening=page.api.openReleasePage(url).then(()=>{finished=true;});
  const request=page.sent.at(-1);
  assert.equal(request.action,'open-release-page');assert.equal(request.url,url);
  page.reply(request,{document_id:'b'.repeat(32)});await Promise.resolve();assert.equal(finished,false);
  page.reply(request);await opening;assert.equal(finished,true);
  const refused=page.api.openReleasePage(url);
  page.reply(page.sent.at(-1),{data:{opened:false}});await assert.rejects(refused,/ios_platform_failed/);
  const retired=page.api.openReleasePage(url);
  page.events.dispatchEvent(new Event('pagehide'));await assert.rejects(retired,/retired/);
  assert.equal(page.timers.size,0);
});

test('returning from external login requests one state refresh; failures hide native payloads', async () => {
  const page = fixture(); let refresh = 0;const sources=[];
  page.events.addEventListener('bilikara:ios-login-return', event => {refresh++;sources.push(event.detail.source);});
  const opening = page.api.openLoginLink('https://account.bilibili.com/');
  page.document.visibilityState = 'hidden'; page.document.dispatchEvent(new Event('visibilitychange'));
  page.document.visibilityState = 'visible'; page.document.dispatchEvent(new Event('visibilitychange'));
  page.reply(page.sent[0]); await opening;
  page.events.dispatchEvent(new Event('focus'));
  assert.equal(refresh, 1);
  assert.deepEqual(sources,['visibilitychange']);
  const failed = fixture({nativeFailure: true});
  await assert.rejects(failed.api.openLoginLink('https://account.bilibili.com/'), error => {
    assert.equal(error.message, 'ios_platform_unavailable'); return true;
  });
  assert.equal(failed.timers.size, 0);
});

test('a BFCache restore creates a new document generation and cannot replay the old opener', async () => {
  const page = fixture(); const old = page.api.openLoginLink('https://account.bilibili.com/');
  const request = page.sent[0]; page.events.dispatchEvent(new Event('pagehide'));
  await assert.rejects(old, /retired/);
  assert.equal(page.api.available(), false);
  const event = new Event('pageshow'); Object.defineProperty(event, 'persisted', {value: true});
  page.events.dispatchEvent(event); assert.equal(page.api.available(), true);
  const fresh = page.api.openLoginLink('https://account.bilibili.com/');
  const current = page.sent.at(-1);
  assert.notEqual(current.document_id, request.document_id);
  assert.equal(current.id, 1);
  page.reply(request); page.reply(current); await fresh;
  assert.equal(page.sent.filter(row => row.action === 'open-bilibili-login').length, 2);
});

test('native adapter validates actual frame/controller/view identity and retains no strong WebView cycle', () => {
  const native = readFileSync(new URL('../src-tauri/src/ios_platform.rs', import.meta.url), 'utf8');
  for (const fact of ['frame.isMainFrame()', 'allows_origin', 'message, webView', 'userContentController()',
    'Weak<HostWebView>', 'openURL_options_completionHandler', 'deadline', 'login_url']) assert.ok(native.includes(fact), fact);
  assert.ok(!native.includes('openURL(&'));
  const startup = JSON.parse(readFileSync(new URL('../src-tauri/capabilities/ios-startup.json', import.meta.url), 'utf8'));
  assert.equal(startup.remote, undefined);
  assert.deepEqual(startup.permissions, ['allow-ios-host-status']);
});

test('Files messages share the admitted iOS document and retire alongside platform calls', async () => {
  const mobile = readFileSync(new URL('../static/local-video-picker.js', import.meta.url), 'utf8');
  const load = page => {
    vm.runInContext('globalThis.window = globalThis', page.context);
    vm.runInContext(mobile, page.context);
    return page.context.BilikaraLocalVideoPicker;
  };
  assert.equal(load(fixture()), undefined, 'no Files channel');
  const frame = fixture({frame: true});
  frame.context.webkit.messageHandlers.bilikaraLocalVideo = {postMessage: assert.fail};
  assert.equal(load(frame), undefined);
  const page = fixture(), messages = [];
  page.context.webkit.messageHandlers.bilikaraLocalVideo = {
    postMessage(text) { messages.push(JSON.parse(text)); },
  };
  const bridge = load(page);
  assert.deepEqual(messages, [{op: 'document', id: 'document'}]);
  const first = page.api.remoteMode.documentId();
  page.document.dispatchEvent(new Event('DOMContentLoaded'));
  assert.deepEqual(page.controls.map(r => r.document_id), [first, first]);
  const choose = bridge.pick('file');
  assert.deepEqual(messages[1], {id: 'video-1', op: 'pick', kind: 'file'});
  assert.equal(page.timers.size, 0);
  page.events.dispatchEvent(new Event('pagehide'));
  assert.equal(await choose, null);
  const restore = new Event('pageshow');
  Object.defineProperty(restore, 'persisted', {value: true});
  page.events.dispatchEvent(restore);
  assert.deepEqual(messages.at(-1), messages[0]);
  const current = page.api.remoteMode.documentId();
  assert.notEqual(first, current);
  const fresh = bridge.pick('folder'), id = messages.at(-1).id;
  assert.notEqual(id, messages[1].id);
  filesReply(page, {id: messages[1].id, ok: true, data: {grant:'late', name:'Old'}});
  filesReply(page, {id, ok:true, data:{grant:'fresh', name:'New'}});
  assert.equal((await fresh).grant, 'fresh');
  assert.equal(page.timers.size, 0);
  assert.equal(page.sent.length, 0, 'selection does not use platform or generic JSON requests');
});

function filesReply(page, answer) {
  page.events.dispatchEvent(new CustomEvent('bilikara:local-video-reply', {detail: JSON.stringify(answer)}));
}

test('iOS Files waits for a person and exposes only translated picker failures', async t => {
  const page = fixture(), {context} = page;
  const read = name => readFileSync(new URL('../static/' + name, import.meta.url), 'utf8');
  const {languages} = JSON.parse(read('i18n.json'));
  let id;
  t.mock.timers.enable({apis: ['setTimeout']});
  Object.assign(context, {setTimeout, clearTimeout});
  context.webkit.messageHandlers.bilikaraLocalVideo = {postMessage(text) { id = JSON.parse(text).id; }};
  vm.runInContext('globalThis.window = globalThis', context);
  vm.runInContext(read('local-video-picker.js'), context);
  for (const [code, key] of Object.entries({permission:'permission', unavailable:'unavailable',
    file_gone:'fileGone', invalid_file:'invalid', too_many_files:'limit'})) {
    const choice = context.BilikaraLocalVideoPicker.pick('file');
    t.mock.timers.tick(60000);
    filesReply(page, {id, ok:false, code});
    await assert.rejects(choice, {code});
    for (const language of ['zh', 'en', 'ja']) {
      assert.ok(languages[language]['localVideo.' + key]?.trim(), language + ' ' + code);
    }
  }
});

test('immersive fullscreen uses typed native replies and retires its document on pagehide', async () => {
  const page = fixture();
  assert.equal(page.controls[0].action, 'document');
  assert.equal(page.controls[0].id, 0);
  await assert.rejects(page.api.setPlayerFullscreen('true'), /request/);
  assert.equal(page.sent.length, 0);
  const entering = page.api.setPlayerFullscreen(true);
  const request = page.sent[0];
  assert.equal(request.action, 'set-player-fullscreen');
  assert.equal(request.active, true);
  page.reply(request, {data: {active: false}});
  await assert.rejects(entering, /failed/);
  const retry = page.api.setPlayerFullscreen(true);
  page.reply(page.sent.at(-1), {data: {active: true}}); await retry;
  let resets = 0;
  page.events.addEventListener('bilikara:ios-fullscreen-reset', () => {resets++;});
  const exit = page.api.setPlayerFullscreen(false);
  page.events.dispatchEvent(new Event('pagehide'));
  await assert.rejects(exit, /retired/);
  assert.equal(resets, 1);
  assert.equal(page.controls.at(-1).action, 'retire');
  assert.equal(page.controls.at(-1).document_id, request.document_id);
  assert.equal(page.timers.size, 0);
});


test('native dock selection is document-bound, bounded, and retired with its page', async () => {
  const page = fixture(); const selected = [];
  page.events.addEventListener('bilikara:ios-dock-select', event => selected.push(event.detail.index));
  const facts = {visible:true,selected:0,labels:['Play','Queue','Request','Users','My'],viewport_width:393,viewport_height:844,dark:false,accent:[200,80,55]};
  const pending = page.api.syncDock(facts);
  const request = page.sent.at(-1);
  assert.equal(request.action, 'sync-dock'); assert.deepEqual(request.dock, facts);
  for (const index of [-1,5,1.5,'1']) page.api._dockSelected({document_id:request.document_id,index});
  page.api._dockSelected({document_id:'b'.repeat(32),index:1});
  assert.deepEqual(selected, []);
  page.api._dockSelected({document_id:request.document_id,index:4});
  assert.deepEqual(selected, [4]);
  page.reply(request, {data:{height:83}}); assert.equal((await pending).height,83);
  page.events.dispatchEvent(new Event('pagehide'));
  page.api._dockSelected({document_id:request.document_id,index:0});
  assert.deepEqual(selected,[4]);
});


test('iOS export waits for the actual Files result, disarms its preparation deadline and distinguishes cancel/failure', async()=>{
  const page=fixture();
  const saving=page.api.saveHistory('image','history',50);
  const request=page.sent.at(-1);
  assert.equal(request.action,'save-history');assert.deepEqual(JSON.parse(JSON.stringify(request.export)),{format:'image',source:'history',pageSize:50});
  let finished=false;saving.then(()=>{finished=true;});
  page.reply(request,{data:{status:'choosing'}});await Promise.resolve();
  assert.equal(finished,false);assert.equal(page.timers.size,0);
  page.reply(request,{data:{status:'saved'}});assert.equal(await saving,true);
  const cancelled=page.api.saveHistory('csv','played',200);page.reply(page.sent.at(-1),{data:{status:'cancelled'}});assert.equal(await cancelled,false);
  const failed=page.api.saveHistory('image','history',50);page.reply(page.sent.at(-1),{data:{status:'failed',errorMessage:'Disk full'}});await assert.rejects(failed,/Disk full/);
  for(const args of [['png','history',50],['csv','../private',50],['image','history',1]])await assert.rejects(page.api.saveHistory(...args),/options/);
  const retired=page.api.saveHistory('csv','played',50);page.reply(page.sent.at(-1),{data:{status:'choosing'}});page.events.dispatchEvent(new Event('pagehide'));await assert.rejects(retired,/retired/);
});

test('a failed iOS export passes on only the export service\'s own reason', () => {
  const native = readFileSync(new URL('../src-tauri/src/ios_export.rs', import.meta.url), 'utf8');
  // export_failure_message itself is tested in ios_bridge_policy.rs.
  assert.match(native, /export_failure_message\(&error\)\s*\.unwrap_or\("无法准备导出文件，请重试"\);\s*finish\(document, id, "failed", Some\(reason\)\)/);
});

test('the page listens only for iOS events that the bridge sends', () => {
  const names = text => new Set([...text.matchAll(/bilikara:ios-[a-z-]+/g)].map(match => match[0]));
  const sent = names(source), directory = new URL('../static/', import.meta.url);
  assert.ok(sent.has('bilikara:ios-back'));
  for (const file of readdirSync(directory).filter(name => name.endsWith('.js'))) {
    for (const name of names(readFileSync(new URL(file, directory), 'utf8'))) assert.ok(sent.has(name), `${file} ${name}`);
  }
});

test('iOS compatibility report opens Files with no client-supplied path or contents', async () => {
  const page = fixture();
  const saved = page.api.saveCastReport();
  const request = page.sent.at(-1);
  assert.equal(request.action, 'save-cast-report');
  assert.deepEqual(Object.keys(request).sort(), ['action', 'document_id', 'id', 'schema_version']);
  page.reply(request, {data:{status:'choosing'}});
  assert.equal(page.timers.size, 0);
  page.reply(request, {data:{status:'saved'}});
  assert.equal(await saved, 'saved');
  const cancelled = page.api.saveCastReport();
  page.reply(page.sent.at(-1), {data:{status:'cancelled'}});
  assert.equal(await cancelled, 'cancelled');
});

test('iOS diagnostics hands only a one-time token to the share sheet, the one way out of the app', async () => {
  const page = fixture();
  const token = 'a'.repeat(43);
  assert.equal(page.api.saveDiagnostics, undefined);
  const sharing = page.api.shareDiagnostics(token);
  const request = page.sent.at(-1);
  assert.equal(request.action, 'share-diagnostics');
  assert.equal(request.diagnostic_token, token);
  assert.equal(request.diagnostic_format, 'zip');
  assert.deepEqual(Object.keys(request).sort(), ['action', 'diagnostic_format', 'diagnostic_token', 'document_id', 'id', 'schema_version']);
  page.reply(request, {data:{status:'choosing'}});
  assert.equal(page.timers.size, 0);
  page.reply(request, {data:{status:'shared'}});
  assert.equal(await sharing, 'shared');
});

test('iOS sharing keeps its token, format and clamped presentation anchor without completing on presentation', async () => {
  const page = fixture(), token = 'a'.repeat(43);
  const button = {getBoundingClientRect:()=>({left:-20,top:760,right:100,bottom:820})};
  const sharing = page.api.shareDiagnostics(token, 'txt', button);
  const request = page.sent.at(-1);
  assert.equal(request.action, 'share-diagnostics');
  assert.equal(request.diagnostic_format, 'txt');
  assert.deepEqual(request.anchor, {x:0,y:0.95,width:0.25,height:0.05});
  let terminal = false; sharing.then(()=>{terminal=true;});
  page.reply(request, {data:{status:'choosing'}}); await Promise.resolve();
  assert.equal(terminal, false); assert.equal(page.timers.size, 0);
  page.reply(request, {document_id:'f'.repeat(32),data:{status:'shared'}}); await Promise.resolve();
  assert.equal(terminal, false);
  page.reply(request, {data:{status:'shared'}}); assert.equal(await sharing, 'shared');
  const cancelled = page.api.shareCastReport();
  const report = page.sent.at(-1);
  assert.deepEqual(Object.keys(report).sort(), ['action','document_id','id','schema_version']);
  assert.equal(report.action, 'share-cast-report');
  page.reply(report, {data:{status:'cancelled'}}); assert.equal(await cancelled, 'cancelled');
  const failed = page.api.shareDiagnostics(token, 'zip');
  page.reply(page.sent.at(-1), {data:{status:'saved'}});
  await assert.rejects(failed, /ios_export_failed/, 'a Files status is not a completed share');
  for (const args of [[token,'html'],['../private','txt'],[token,'TXT']]) {
    const count = page.sent.length;
    await assert.rejects(page.api.shareDiagnostics(...args), /options/);
    assert.equal(page.sent.length, count);
  }
  const retired = page.api.shareDiagnostics(token, 'zip');
  page.reply(page.sent.at(-1), {data:{status:'choosing'}});
  page.events.dispatchEvent(new Event('pagehide')); await assert.rejects(retired, /retired/);
});

test('the owned iOS Host prepares each diagnostic once and waits for the result of the share sheet', async () => {
  const app = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
  const action = app.slice(app.indexOf('async function exportIosDiagnostics('),
    app.indexOf('// Mobile hosts end without the desktop exit cleanup'));
  const token = 'a'.repeat(43), calls = [], messages = [];
  let picker = Promise.withResolvers();
  const state = {diagnosticsBusy:false};
  const label = {dataset:{i18n:'service.shareDiagnostics'},textContent:''};
  const button = {disabled:false,querySelector:()=>label};
  const elements = {diagnosticShareButton:button,diagnosticFormatSelect:{value:'zip'}};
  const actions = vm.runInNewContext(action + '\n({share:exportIosDiagnostics})', {
    document:{documentElement:{dataset:{nativeHost:'true', hostPlatform:'ios'}}},
    state, elements, setDiagnosticsBusy:busy => {state.diagnosticsBusy = busy;},
    setAppMessage:(...args) => messages.push(args), t:key => key,
    diagnosticResponse:async path => {calls.push(path);return {json:async()=>({data:{token}})};},
    saveTauriBackendDownload:() => assert.fail('iOS does not use the desktop command'),
    window:{BilikaraIosPlatform:{shareDiagnostics:(value,format,anchor)=>{assert.equal(anchor,button);calls.push([value,format]);return picker.promise;}}},
  });
  const pending = actions.share();
  await actions.share();
  assert.equal(state.diagnosticsBusy, true);
  picker.resolve('shared');
  await pending;
  assert.deepEqual(calls, ['/api/diagnostics/prepare', [token,'zip']]);
  assert.deepEqual(messages, [['service.diagnosticsGenerating'], ['service.diagnosticsShareCompleted']]);
  assert.equal(state.diagnosticsBusy, false);
  picker = Promise.withResolvers();
  elements.diagnosticFormatSelect.value = 'txt';
  const cancelled = actions.share();
  picker.resolve('cancelled');
  await cancelled;
  assert.deepEqual(messages.at(-1), ['']);
  assert.equal(state.diagnosticsBusy, false);
  assert.deepEqual(calls.at(-1), [token,'txt']);
  assert.equal(label.dataset.i18n, 'service.shareDiagnostics');
  picker = Promise.withResolvers();
  const failed = actions.share();
  await Promise.resolve();
  picker.reject(new Error('private cache path'));
  await failed;
  assert.deepEqual(messages.at(-1), ['service.diagnosticsExportFailed', true]);
  assert.equal(state.diagnosticsBusy, false);
});

test('iOS diagnostic controls remain unavailable until the owned bridge supplies the share sheet', async () => {
  const app=readFileSync(new URL('../static/app.js',import.meta.url),'utf8');
  const source=app.slice(app.indexOf('async function setupDiagnosticsButtons()'),app.indexOf('async function refreshAndroidDiagnosticsSupport()'));
  for(const ready of [false,true]){
    const dataset={nativeHost:'true',hostPlatform:'ios'},calls=[];
    const label={dataset:{i18n:'service.downloadDiagnostics'},textContent:''};
    const control=()=>({hidden:true,addEventListener:(...args)=>calls.push(args),querySelector:()=>label});
    const elements={diagnosticCopyButton:control(),diagnosticPackageButton:{...control(),hidden:false},diagnosticShareButton:control(),diagnosticFormatControl:control()};
    const setup=vm.runInNewContext(source+'\nsetupDiagnosticsButtons',{document:{documentElement:{dataset}},elements,t:key=>key,
      copyDiagnosticsMarkdown(){},downloadDiagnosticsPackage(){},exportIosDiagnostics(){},
      window:{BilikaraIosPlatform:{available:()=>ready,shareDiagnostics(){}}}});
    await setup();
    assert.equal(elements.diagnosticFormatControl.hidden,!ready);
    assert.equal(elements.diagnosticShareButton.hidden,!ready);
    assert.equal(dataset.diagnosticsExport,ready?'true':undefined);
    assert.equal(elements.diagnosticPackageButton.hidden,true,'the share sheet saves to Files as well');
    assert.equal(calls.length,ready?2:1,'the copy action survives an unavailable platform bridge');
  }
});

test('video opener has a separate action and retains document cancellation without login refresh',async()=>{
  const page=fixture();let refresh=0;page.events.addEventListener('bilikara:ios-login-return',()=>refresh++);
  const opening=page.api.openBilibiliVideo('https://www.bilibili.com/video/BV1yyjzzCEQn?p=2');
  const request=page.sent[0];assert.equal(request.action,'open-bilibili-video');
  page.reply(request,{document_id:'f'.repeat(32)});assert.equal(page.timers.size,1);
  page.reply(request);await opening;
  page.document.visibilityState='hidden';page.document.dispatchEvent(new Event('visibilitychange'));
  page.document.visibilityState='visible';page.document.dispatchEvent(new Event('visibilitychange'));assert.equal(refresh,0);
  const pending=page.api.openBilibiliVideo('https://www.bilibili.com/video/BV1yyjzzCEQn');
  page.events.dispatchEvent(new Event('pagehide'));await assert.rejects(pending,/retired/);
  assert.equal(page.sent.at(-1).action,'cancel');
});

test('native JSON bridge has independent limits, cancellation and no second POST attempt',async()=>{
  const page=fixture({http:true}),controller=new AbortController();
  const request={method:'POST',path:'/api/player/control',client_id:'fixture',body:{action:'pause'}};
  const operation=page.api.requestJson(request,controller.signal);await Promise.resolve();
  const sent=page.sent.find(r=>r.action==='request-json');assert.ok(sent);assert.deepEqual(sent.json_request,request);
  controller.abort();await assert.rejects(operation,e=>e.name==='AbortError');
  assert.equal(page.sent.filter(r=>r.action==='request-json').length,1);
  assert.ok(page.sent.some(r=>r.action==='cancel'&&r.id===sent.id));
  page.reply(sent,{data:{status:200,body:{ok:true}}});
  const next=page.api.requestJson({...request,method:'GET',body:undefined});await Promise.resolve();
  const current=page.sent.at(-1);page.reply(current,{data:{status:409,body:{ok:false,code:'stale_program'}}});
  assert.deepEqual(await next,{status:409,body:{ok:false,code:'stale_program'}});
  assert.equal(page.timers.size,0);
});

test('only first scanner qualification receives its native work budget', async () => {
  for (const [request, deadline] of [
    [{method:'POST',path:'/api/player/automatic-volume',body:{action:'enable',enabled:true}},130000],
    [{method:'POST',path:'/api/player/automatic-volume',body:{action:'enable',enabled:false}},35000],
    [{method:'POST',path:'/api/player/automatic-volume',body:{action:'cancel',enabled:true}},35000],
    [{method:'POST',path:'/api/player/control',body:{action:'pause'}},35000],
    [{method:'GET',path:'/api/state'},35000],
  ]) {
    const page=fixture({http:true}), operation=page.api.requestJson(request);
    await Promise.resolve();
    assert.deepEqual([...page.timerDelays.values()],[deadline]);
    page.reply(page.sent.at(-1),{data:{status:200,body:{ok:true}}});
    assert.equal((await operation).status,200);
    assert.equal(page.timers.size,0);
    assert.equal(page.sent.filter(value=>value.action==='request-json').length,1);
  }
});

test('isolated Remote request stays document-bound through presentation, return and cancellation',async()=>{
  const page=fixture();let finished=false,presented=0;
  page.events.addEventListener('bilikara:ios-remote-presented',()=>presented++);
  const work=page.api.remoteMode.open('http://192.168.1.2:8000/remote','l'.repeat(43),'host-client','en').then(value=>{finished=true;return value;});
  const sent=page.sent.at(-1);
  assert.equal(sent.remote.theme,'light');assert.equal(sent.action,'open-remote-mode');assert.equal(sent.remote.lease_id,'l'.repeat(43));
  assert.equal(sent.document_id,page.api.remoteMode.documentId());
  page.reply(sent,{document_id:'b'.repeat(32),data:{status:'presented'}});assert.equal(presented,0);
  page.reply(sent,{data:{status:'presented'}});await Promise.resolve();
  assert.equal(presented,1);assert.equal(finished,false);assert.equal(page.timers.size,0);
  page.reply(sent,{data:{status:'returned',restored:false}});assert.equal((await work).status,'returned');
  const controller=new AbortController();
  const cancelled=page.api.remoteMode.open('http://192.168.1.2:8000/remote','m'.repeat(43),'host-client','en',controller.signal);
  let cancelledFinished=false;void cancelled.then(()=>{cancelledFinished=true;});
  const cancelledMessage=page.sent.at(-1);controller.abort();await Promise.resolve();
  assert.equal(page.sent.at(-1).action,'cancel-remote-mode');assert.equal(page.sent.at(-1).id,cancelledMessage.id);
  assert.equal(cancelledFinished,false,'Cancel must wait for native end/dismiss, not just dispatch');
  page.reply(cancelledMessage,{data:{status:'presented'}});assert.equal(presented,1);
  assert.equal(cancelledFinished,false);assert.equal(page.timers.size,1);
  page.reply(cancelledMessage,{data:{status:'failed',errorCode:'ios_remote_cancelled'}});
  assert.equal((await cancelled).errorCode,'ios_remote_cancelled');assert.equal(page.timers.size,0);
  let expiredFinished=false;
  const expired=page.api.remoteMode.open('http://192.168.1.2:8000/remote','n'.repeat(43),'host-client','en');
  void expired.then(()=>{expiredFinished=true;});const expiredMessage=page.sent.at(-1);
  page.timers.values().next().value();await Promise.resolve();
  assert.equal(page.sent.at(-1).action,'cancel-remote-mode');assert.equal(expiredFinished,false);
  page.reply(expiredMessage,{data:{status:'failed',errorCode:'ios_remote_cancelled',native_closed:true}});
  assert.equal((await expired).errorCode,'ios_remote_cancelled');
  const retired=page.api.remoteMode.open('http://192.168.1.2:8000/remote','o'.repeat(43),'host-client','en');
  const old=page.sent.at(-1);page.events.dispatchEvent(new Event('pagehide'));await assert.rejects(retired,/retired/);
  page.reply(old,{data:{status:'returned'}});assert.equal(page.timers.size,0);
});


test('new Host document waits for an explicit native closed receipt, and retirement cannot satisfy another document',async()=>{
  const page=fixture();let settled=false;
  const work=page.api.remoteMode.waitClosed().then(()=>{settled=true;});const request=page.sent.at(-1);
  assert.equal(request.action,'wait-remote-mode-close');
  page.reply(request,{document_id:'b'.repeat(32),data:{native_closed:true}});await Promise.resolve();assert.equal(settled,false);
  page.reply(request,{data:{native_closed:true}});await work;assert.equal(settled,true);
  const unconfirmed=page.api.remoteMode.waitClosed();const other=page.sent.at(-1);
  page.reply(other,{data:{native_closed:false}});await assert.rejects(unconfirmed,/closing/);
  const retired=page.api.remoteMode.waitClosed();const old=page.sent.at(-1);
  page.events.dispatchEvent(new Event('pagehide'));await assert.rejects(retired,/retired/);
  page.reply(old,{data:{native_closed:true}});assert.equal(page.timers.size,0);
});
