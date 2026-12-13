import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import test from 'node:test';
import vm from 'node:vm';

const require = createRequire(import.meta.url);
const {keyboardInset} = require('../static/ios-host.js');
const source = readFileSync(new URL('../static/ios-host.js', import.meta.url), 'utf8');

test('iOS keyboard measurements distinguish editing, viewport panning and pinch zoom', () => {
  assert.equal(keyboardInset({height:520,offsetTop:0,scale:1},844,true),324);
  assert.equal(keyboardInset({height:520,offsetTop:40,scale:1},844,true),284);
  assert.equal(keyboardInset({height:520,offsetTop:0,scale:2},844,true),0);
  assert.equal(keyboardInset({height:520,offsetTop:0,scale:1},844,false),0);
  assert.equal(keyboardInset({height:900,offsetTop:0,scale:1},844,true),0);
  assert.equal(keyboardInset({height:NaN,offsetTop:0,scale:1},844,true),0);
  assert.equal(keyboardInset(null,844,true),0);
});

function events(target = {}) {
  const listeners = new Map();
  return Object.assign(target, {listeners,
    addEventListener(name, fn) {if (!listeners.has(name)) listeners.set(name,new Set()); listeners.get(name).add(fn);},
    removeEventListener(name, fn) {listeners.get(name)?.delete(fn);},
    emit(name) {for (const fn of listeners.get(name) || []) fn();},
  });
}

test('iOS viewport adaptation coalesces events and releases/reinstalls listeners without touching media', () => {
  const styles = new Map(), frames = new Map();
  const viewport = events({height:844,offsetTop:0,scale:1});
  let sequence = 0, editing = false, scrolls = 0;
  const context = events({visualViewport:viewport,innerHeight:844,
    requestAnimationFrame(fn) {frames.set(++sequence,fn);return sequence;},
    cancelAnimationFrame(id) {frames.delete(id);},
    document: events({documentElement:{dataset:{nativeHost:'true',hostPlatform:'ios'},style:{
      setProperty:(key,value)=>styles.set(key,value),removeProperty:key=>styles.delete(key)}},
      activeElement:{matches:()=>editing,closest:()=>null,scrollIntoView:()=>scrolls++,
        getBoundingClientRect:()=>({top:80,bottom:120})}}),
  });
  vm.runInNewContext(source,context);
  const flush = () => {for(const [id,fn] of frames){frames.delete(id);fn();}};
  flush(); editing = true; viewport.height = 520;
  viewport.emit('resize'); viewport.emit('scroll'); context.document.emit('focusin');
  assert.equal(frames.size,1);
  flush();
  assert.equal(styles.get('--mobile-ime-height'),'324px');
  assert.equal(scrolls,0,'a top input fully above the keyboard must not scroll the page (IOS-09-09)');
  viewport.scale = 2; viewport.emit('resize'); flush();
  assert.equal(styles.get('--mobile-ime-height'),'0px');
  context.emit('pagehide');
  assert.equal(viewport.listeners.get('resize').size,0);
  assert.equal(context.document.listeners.get('focusin').size,0);
  assert.equal(styles.has('--mobile-ime-height'),false);
  context.emit('pageshow'); context.emit('pageshow');
  assert.equal(viewport.listeners.get('resize').size,1);
  assert.equal(context.document.listeners.get('focusin').size,1);
  viewport.scale = 1; flush();
  assert.equal(styles.get('--mobile-ime-height'),'324px');
  editing = false; context.document.emit('focusout'); flush();
  assert.equal(styles.get('--mobile-ime-height'),'0px');
  assert.equal(context.BilikaraIOSHost.diagnostics().keyboard_inset,0);
  assert.equal(scrolls,0);
});

test('iOS keyboard scrolls only an occluded field, by the minimum owner distance (IOS-09-09)', () => {
  const styles = new Map(), frames = new Map();
  const viewport = events({height:844,offsetTop:0,scale:1});
  let sequence = 0, intoView = 0;
  const body = {};
  const owner = {parentElement:body,scrollTop:0,scrollHeight:2000,clientHeight:700,
    getBoundingClientRect:()=>({top:0,bottom:700})}; // Scrollport extends under the keyboard.
  // Lower field at layout y 600..640 inside a real scroll owner.
  const field = {parentElement:owner,matches:()=>true,closest:()=>null,scrollIntoView:()=>intoView++,
    getBoundingClientRect:()=>({top:600-owner.scrollTop,bottom:640-owner.scrollTop})};
  const context = events({visualViewport:viewport,innerHeight:844,
    getComputedStyle:element=>({overflowY:element===owner?'auto':'visible',getPropertyValue:()=>''}),
    requestAnimationFrame(fn) {frames.set(++sequence,fn);return sequence;},
    cancelAnimationFrame(id) {frames.delete(id);},
    document: events({body,documentElement:{dataset:{nativeHost:'true',hostPlatform:'ios'},style:{
      setProperty:(key,value)=>styles.set(key,value),removeProperty:key=>styles.delete(key),getPropertyValue:key=>styles.get(key)||''}},
      activeElement:field}),
  });
  vm.runInNewContext(source,context);
  const flush = () => {for(const [id,fn] of frames){frames.delete(id);fn();}};
  flush();
  // (B) Keyboard covers y >= 520: bottom edge + 4px focus room must land on the keyboard edge.
  viewport.height = 520; viewport.emit('resize'); flush();
  assert.equal(styles.get('--mobile-ime-height'),'324px');
  assert.equal(owner.scrollTop,640+4-520,'minimal local scroll of the nearest owner');
  assert.equal(intoView,0,'no document-wide scrollIntoView when a real owner can scroll');
  viewport.emit('scroll'); context.document.emit('scroll'); flush();
  assert.equal(owner.scrollTop,124,'a now-visible field is not scrolled again');
  // (C) Dismissal adds no further offset.
  viewport.height = 844; viewport.emit('resize'); flush();
  assert.equal(styles.get('--mobile-ime-height'),'0px');
  assert.equal(owner.scrollTop,124); assert.equal(intoView,0);
  // WK native pan already shows the field (visual viewport 124..644): no double compensation.
  owner.scrollTop = 0; viewport.offsetTop = 124; viewport.height = 520; viewport.emit('resize'); flush();
  assert.equal(styles.get('--mobile-ime-height'),'200px');
  assert.equal(owner.scrollTop,0); assert.equal(intoView,0);
  // P0-UI-2: another field can be occluded while that same keyboard stays open.
  context.document.activeElement={...field,getBoundingClientRect:()=>({top:660-owner.scrollTop,bottom:700-owner.scrollTop})};
  context.document.emit('focusin');flush();
  assert.equal(owner.scrollTop,60,'focus changes must recheck visibility even when the inset stays 200px');
  assert.equal(intoView,0);
  context.document.activeElement=field;owner.scrollTop=0;
  // Without a scrollable owner the occluded field falls back to one nearest scrollIntoView.
  viewport.offsetTop = 0; viewport.height = 844; viewport.emit('resize'); flush();
  owner.scrollHeight = 700; viewport.height = 520; viewport.emit('resize'); flush();
  assert.equal(owner.scrollTop,0); assert.equal(intoView,1);
});

test('iOS viewport adapter leaves Android, desktop and ordinary pages alone', () => {
  for (const dataset of [{hostPlatform:'android',nativeHost:'true'}, {hostPlatform:'desktop',nativeHost:'true'},
    {hostPlatform:'ios'}, {}]) {
    const context = {document:{documentElement:{dataset}}};
    vm.runInNewContext(source,context);
    assert.equal(context.BilikaraIOSHost,undefined);
  }
});

test('iOS native-dock indicator falls back to the layout viewport when visualViewport is unavailable', () => {
  const styles = new Map([['--ios-native-dock-height','83px']]), frames = new Map(), attrs = new Set();
  let sequence = 0, indicator;
  const owner = {scrollTop:100,scrollHeight:1800,clientHeight:764,
    closest:()=>null,getClientRects:()=>[{}],getBoundingClientRect:()=>({top:80,bottom:844,right:390}),
    setAttribute:name=>attrs.add(name),removeAttribute:name=>attrs.delete(name)};
  const root = {dataset:{nativeHost:'true',hostPlatform:'ios',hostLayout:'portrait',hostPage:'my',iosNativeDock:'true'},
    style:{setProperty:(key,value)=>styles.set(key,value),getPropertyValue:key=>styles.get(key)||'',removeProperty:key=>styles.delete(key)}};
  const context = events({innerHeight:844,innerWidth:390,CSS:{supports:()=>true},
    getComputedStyle:()=>({visibility:'visible',getPropertyValue:key=>({'--ios-safe-top':'20px','--ios-safe-bottom':'34px'}[key]||'')}),
    requestAnimationFrame(fn){frames.set(++sequence,fn);return sequence;},cancelAnimationFrame:id=>frames.delete(id),
    document:events({documentElement:root,activeElement:null,
      body:{classList:{contains:()=>false},append:node=>{indicator=node;}},
      querySelectorAll:selector=>selector==='#android-my-scroll'?[owner]:[],
      createElement:()=>({hidden:true,setAttribute(){},classList:{contains:()=>false},style:{setProperty(){}},remove(){}}),
    }),
  });
  vm.runInNewContext(source,context);
  const flush = () => {for(const [id,fn] of frames){frames.delete(id);fn();}};
  assert.doesNotThrow(flush,'an acknowledged native dock must not require the optional visualViewport API');
  assert.equal(context.BilikaraIOSHost.diagnostics().visual_viewport,false);
  assert.equal(context.BilikaraIOSHost.diagnostics().keyboard_inset,0);
  assert.equal(attrs.has('data-ios-scroll-indicator'),true);
  assert.equal(indicator.hidden,false);
  assert.equal(indicator.style.top,'80px');
  assert.equal(indicator.style.height,'681px','indicator ends at layout viewport height minus the native dock');
  context.innerHeight=744;context.emit('resize');flush();
  assert.equal(indicator.style.height,'581px','layout viewport resizing still updates the visible band');
  context.emit('pagehide');
  assert.equal(attrs.has('data-ios-scroll-indicator'),false);
});

test('iOS dock watches content/font geometry once and releases observers across page retirement', () => {
  const styles=new Map(),frames=new Map(),resizes=[],mutations=[];
  let height=14,sequence=0;
  const icon={tagName:'svg',scrollHeight:99,getClientRects:()=>[{}],getBoundingClientRect:()=>({height:24})};
  const label={tagName:'SPAN',get scrollHeight(){return height;},getClientRects:()=>[{}],getBoundingClientRect:()=>({height})};
  const dock={removeAttribute(){},getClientRects:()=>[{}],querySelectorAll:selector=>selector==='button'?[{children:[icon,label]}]:[icon,label]};
  const context=events({innerHeight:844,getComputedStyle:()=>({rowGap:'3px',paddingTop:'2px',paddingBottom:'2px'}),
    requestAnimationFrame(fn){frames.set(++sequence,fn);return sequence;},cancelAnimationFrame:id=>frames.delete(id),
    ResizeObserver:class{constructor(callback){this.callback=callback;this.nodes=new Set();resizes.push(this);}
      observe(node){this.nodes.add(node);}unobserve(node){this.nodes.delete(node);}disconnect(){this.nodes.clear();}},
    MutationObserver:class{constructor(callback){this.callback=callback;mutations.push(this);}observe(){this.active=true;}disconnect(){this.active=false;}},
    document:events({activeElement:null,getElementById:()=>dock,documentElement:{dataset:{nativeHost:'true',hostPlatform:'ios',hostLayout:'portrait'},
      style:{setProperty:(key,value)=>styles.set(key,value),getPropertyValue:key=>styles.get(key)||'',removeProperty:key=>styles.delete(key)}}}),
  });
  vm.runInNewContext(source,context);
  const flush=()=>{for(const[id,fn]of frames){frames.delete(id);fn();}};
  flush();assert.equal(styles.get('--ios-dock-button-height'),'45px','SVG scroll overflow is not layout height');
  height=42;for(let i=0;i<100;i++){resizes[0].callback();mutations[0].callback();}
  assert.equal(frames.size,1);flush();assert.equal(styles.get('--ios-dock-button-height'),'73px');
  assert.equal(resizes[0].nodes.size,2);
  context.emit('pagehide');assert.equal(resizes[0].nodes.size,0);assert.equal(mutations[0].active,false);
  assert.equal(styles.has('--ios-dock-button-height'),false);
  resizes[0].callback();mutations[0].callback();
  assert.equal(frames.size,0,'retired callbacks cannot restore insets');
  assert.equal(resizes[0].nodes.size,0);
  context.emit('pageshow');context.emit('pageshow');flush();
  assert.equal(resizes.length,1);assert.equal(resizes[0].nodes.size,2);assert.equal(mutations[0].active,true);
});

test('Android system/export adapters require Android identity even when bridge-shaped objects exist', () => {
  for (const platform of ['ios','desktop',undefined]) for (const file of ['android-platform.js','android-export.js']) {
    const context = {document:{documentElement:{dataset:{nativeHost:'true',hostPlatform:platform}}},
      BilikaraHostPlatform:{postMessage(){assert.fail('foreign platform command');}},
      BilikaraHostExport:{postMessage(){assert.fail('foreign platform export');}}};
    vm.runInNewContext(readFileSync(new URL('../static/'+file,import.meta.url),'utf8'),context);
    assert.equal(context.BilikaraAndroidPlatform,undefined);
    assert.equal(context.BilikaraAndroidExport,undefined);
    assert.equal(context.document.documentElement.dataset.nativeExportReady,undefined);
  }
});

test('Android Wi-Fi guidance uses fixed native actions and allows two minutes for permission', async () => {
  const calls = [], timeouts = [];
  const bridge = {postMessage:wire => calls.push(JSON.parse(wire))};
  const context = {
    BilikaraHostPlatform:bridge,
    document:{documentElement:{dataset:{hostPlatform:'android',nativeHost:'true'}},getElementById:() => null},
    setTimeout:(_fn,ms) => timeouts.push(ms), clearTimeout() {}
  };
  vm.runInNewContext(readFileSync(new URL('../static/android-platform.js',import.meta.url),'utf8'),context);
  for (const [method,action,ms] of [
    ['requestWifiDetectionPermission','request-wifi-detection-permission',120000],
    ['openLocationSettings','open-location-settings',30000],
    ['openWifiSettings','open-wifi-settings',30000]
  ]) {
    const result = context.BilikaraAndroidPlatform[method]();
    const {id,...body} = calls.at(-1);
    assert.deepEqual(body,{action});
    assert.equal(timeouts.at(-1),ms);
    bridge.onmessage({data:JSON.stringify({id,ok:false,code:'permission_unavailable'})});
    await assert.rejects(result,{code:'permission_unavailable'});
  }
});

test('Android playback workarounds require both the native platform and the engine identity', () => {
  const app = readFileSync(new URL('../static/app.js',import.meta.url),'utf8');
  const fragment = app.slice(app.indexOf('function isAndroidNativePlaybackRuntime()'),app.indexOf('function clearSplitAudioClockRecovery('));
  for (const [platform,ua,expected] of [['android','Android Chrome/133',true], ['ios','Android Chrome/133',false],
    ['ios','iPhone AppleWebKit/605.1.15',false], ['desktop','Android Chrome/133',false]]) {
    const context = {document:{documentElement:{dataset:{nativeHost:'true',hostPlatform:platform}}},navigator:{userAgent:ua}};
    assert.equal(vm.runInNewContext(fragment+'\nisAndroidNativePlaybackRuntime()',context),expected);
  }
});

test('Android diagnostics bridge passes only the token and selected format', async () => {
  const calls = [], timeouts = [];
  const bridge = {postMessage: wire => calls.push(JSON.parse(wire))};
  const context = {BilikaraHostPlatform:bridge, setTimeout:(_,ms) => timeouts.push(ms), clearTimeout() {},
    document:{documentElement:{dataset:{nativeHost:'true',hostPlatform:'android'}},getElementById:() => null}};
  vm.runInNewContext(readFileSync(new URL('../static/android-platform.js',import.meta.url),'utf8'),context);
  for (const format of ['txt','zip','copy']) {
    const copying = format === 'copy';
    const result = copying ? context.BilikaraAndroidPlatform.copyDiagnostics('report')
      : context.BilikaraAndroidPlatform.shareDiagnostics('report',format);
    const {id,...body} = calls.at(-1);
    assert.deepEqual(body,copying ? {action:'copy-diagnostics',token:'report'} : {action:'share-diagnostics',token:'report',format});
    assert.equal(timeouts.at(-1),copying ? 30000 : 60000);
    bridge.onmessage({data:JSON.stringify({id,ok:true,data:{[copying ? 'copied' : 'shared']:true}})});
    assert.equal((await result)[copying ? 'copied' : 'shared'],true);
  }
});

test('diagnostic controls select only supported platform bridges and guard the whole operation', async () => {
  const source = readFileSync(new URL('../static/app.js',import.meta.url),'utf8');
  const actions = source.slice(source.indexOf('async function exportAndroidDiagnostics('),source.indexOf('async function copyDiagnosticsMarkdown('));
  for (const [platform, supported] of [['desktop',false], ['ios',false], ['ios','partial'], ['ios',true], ['android','unsupported'], ['android','failed'], ['android',true]]) {
    const dataset = {nativeHost:'true',hostPlatform:platform};
    const calls = [], messages = [];
    const pause = Promise.withResolvers();
    function button(key) {
      const label = {dataset:{i18n:key},textContent:key};
      return {disabled:false,hidden:false,label,classList:{add(){}},querySelector:() => label,
        setAttribute(key,val){this[key]=val;},removeAttribute(key){delete this[key];},addEventListener(_,listener){assert.ok(!this.click,'single click listener');this.click=listener;},
        removeEventListener(_,listener){assert.equal(this.click,listener);delete this.click;}};
    }
    const copy=button('copy'), txt=button('txt'), zip=button('zip'), share=button('share'), format={hidden:true};
    txt.hidden=true;share.hidden=true;
    const bridge={environment: async () => {
        if (supported === 'failed') throw new Error('bridge unavailable');
        return supported === 'unsupported' ? {diagnostics_export:'true'} : {diagnostics_export:supported};
      },
      shareDiagnostics: async (...args) => {
        assert.equal((args[1] === 'txt' ? txt : zip).label.textContent,'service.sharingDiagnostics');
        calls.push(args);
      },
      copyDiagnostics: async token => {calls.push([token]);throw Object.assign(new Error(),{code:'diagnostics_clipboard_too_large'});}};
    const iosBridge=supported===true?{available:()=>true,saveDiagnostics(){},shareDiagnostics(){}}
      :supported==='partial'?{available:()=>true,saveDiagnostics(){}}:undefined;
    const context={window:{BilikaraAndroidPlatform:bridge,BilikaraIosPlatform:iosBridge},document:{documentElement:{dataset},getElementById:() => ({dataset:{}})},
      state:{},t:key=>key,setAppMessage:(...args)=>messages.push(args),
      elements:{diagnosticCopyButton:copy,diagnosticTextButton:txt,diagnosticPackageButton:zip,diagnosticShareButton:share,diagnosticFormatControl:format},
      copyDiagnosticsMarkdown(){calls.push("legacy-copy");},downloadDiagnosticsPackage(){},
      exportIosDiagnostics(button,sharing){assert.equal(button,share);assert.equal(sharing,true);calls.push('ios-share');},
      diagnosticResponse:async path=>{calls.push(path);await pause.promise;return {json:async()=>({data:{token:'once'}})};}};
    await vm.runInNewContext(actions+'\nsetupDiagnosticsButtons()',context);
    if (platform === 'ios') {
      assert.equal(copy.click,context.copyDiagnosticsMarkdown);
      assert.equal(zip.click,supported===true?context.downloadDiagnosticsPackage:undefined);
      assert.equal(share.hidden,supported!==true);
      assert.equal(format.hidden,supported!==true);
      assert.equal(dataset.diagnosticsExport,supported===true?'true':undefined);
      assert.equal(txt.hidden,true,'Android TXT share action is not reused as a Files action');
      if(supported===true){share.click();assert.deepEqual(calls,['ios-share']);}
      else assert.equal(share.click,undefined,'a missing share capability exposes no partial native tool group');
    } else if (platform !== 'android') {
      assert.equal(copy.click,context.copyDiagnosticsMarkdown);
      assert.equal(zip.click,context.downloadDiagnosticsPackage);
      assert.equal(txt.hidden,true);
    } else if (supported !== true) {
      assert.equal(dataset.diagnosticsExport,undefined);
      assert.equal(txt.hidden,true);
      assert.equal(copy.click,context.copyDiagnosticsMarkdown);
      copy.click();
      assert.deepEqual(calls,['legacy-copy']);
      assert.equal(zip.click,undefined);
      assert.match(source, /if \(nextWorkspace === "settings"\) void refreshAndroidDiagnosticsSupport\(\)/);
      bridge.environment=async()=>({diagnostics_export:true});
      await vm.runInNewContext('Promise.all([refreshAndroidDiagnosticsSupport(),refreshAndroidDiagnosticsSupport()])',context);
      assert.equal(dataset.diagnosticsExport,'true');
      assert.equal(txt.hidden,false);
      pause.resolve();
      await copy.click();
      assert.deepEqual(calls,['legacy-copy','/api/diagnostics/prepare',['once']]);
    } else {
      assert.equal(dataset.diagnosticsExport,'true');
      assert.equal(txt.hidden,false);
      zip.disabled=true;
      const pending=txt.click();
      await copy.click();
      await txt.click();
      assert.deepEqual(calls,['/api/diagnostics/prepare']);
      assert.equal(txt['aria-busy'],'true');
      assert.ok(txt.disabled && copy.disabled);
      pause.resolve();
      await pending;
      assert.deepEqual(calls.at(-1),['once','txt']);
      assert.equal(txt['aria-busy'],undefined);
      assert.equal(txt.label.textContent,'txt');
      assert.ok(!copy.disabled && !txt.disabled && zip.disabled);
      await copy.click();
      assert.deepEqual(messages.at(-1),['service.diagnosticsTooLargeForClipboard',true,'service.diagnosticsTooLargeForClipboard','diagnostics_clipboard_too_large']);
      assert.equal(copy['aria-busy'],undefined);
      assert.equal(copy.disabled,false);
      zip.disabled=false;
      await zip.click();
      assert.deepEqual(calls.at(-1),['once','zip']);
    }
  }
});

test('Android asks for the previous process exit only for an export, with explicit fallbacks', async () => {
  const app = readFileSync(new URL('../static/app.js',import.meta.url),'utf8').replace(/\r\n/g,'\n');
  const start = app.indexOf('async function androidDiagnosticEnvironment()');
  const fragment = app.slice(start, app.indexOf('\n}\n', start) + 3);
  assert.ok(start > 0);
  const run = async previousExit => {
    const counts = {environment:0, previousExit:0};
    const bridge = {environment: async () => { counts.environment += 1; return {sdk:36}; }};
    if (previousExit) bridge.previousExit = () => { counts.previousExit += 1; return previousExit(); };
    const value = await vm.runInNewContext(fragment + '\nandroidDiagnosticEnvironment()', {globalThis:{BilikaraAndroidPlatform:bridge}});
    // Plain copies: objects made in the VM realm have its prototypes.
    return {value: JSON.parse(JSON.stringify(value)), counts};
  };
  const exit = {available:true,reason:'low_memory',reason_code:3};
  assert.deepEqual(await run(async () => exit), {value:{sdk:36,previous_exit:exit}, counts:{environment:1,previousExit:1}});
  const timeout = Object.assign(new Error('timeout'), {code:'timeout'});
  assert.deepEqual((await run(() => Promise.reject(timeout))).value.previous_exit, {available:false,reason:'query_timeout'});
  assert.deepEqual((await run(() => Promise.reject(new Error('refused')))).value.previous_exit, {available:false,reason:'query_failed'});
  assert.equal(await vm.runInNewContext(fragment + '\nandroidDiagnosticEnvironment()', {globalThis:{}}), undefined);
  // Startup capability probes and update checks use the light environment only.
  const support = app.slice(app.indexOf('async function refreshAndroidDiagnosticsSupport()'));
  assert.ok(!support.slice(0, support.indexOf('\n}\n')).includes('previousExit'));
  assert.ok(!readFileSync(new URL('../static/host-updates.js',import.meta.url),'utf8').includes('previousExit'));
  assert.equal(app.split('androidDiagnosticEnvironment()').length - 1, 2, 'defined once, used by the export only');
  // The bridge itself: its own short deadline and a typed timeout.
  const calls = [], timers = [];
  const bridge = {postMessage: wire => calls.push(JSON.parse(wire))};
  const context = {BilikaraHostPlatform:bridge, setTimeout:(fn,ms) => { timers.push([fn,ms]); return timers.length; }, clearTimeout() {},
    document:{documentElement:{dataset:{nativeHost:'true',hostPlatform:'android'}},getElementById:() => null}};
  vm.runInNewContext(readFileSync(new URL('../static/android-platform.js',import.meta.url),'utf8'),context);
  const pending = context.BilikaraAndroidPlatform.previousExit();
  const {id, ...body} = calls.at(-1);
  assert.deepEqual(body, {action:'previous-exit'});
  assert.equal(timers.at(-1)[1], 4000);
  timers.at(-1)[0]();
  await assert.rejects(pending, {code:'timeout'});
  assert.ok(id);
});
