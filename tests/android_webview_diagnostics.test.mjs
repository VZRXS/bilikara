import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import test, { afterEach } from 'node:test';

const bootstrap = readFileSync(new URL('../static/android-alpha.js', import.meta.url), 'utf8');
const native = readFileSync(new URL('../src-tauri/gen/android/app/src/main/java/com/bilikara/app/HostWebViewDiagnostics.kt', import.meta.url), 'utf8');
const probe = /internal val PROBE = """([\s\S]*?)"""\.trimIndent\(\)/u.exec(native)[1];
const valid = {schema_version: 3, stage: 'native-host-alpha', backend: 'rust', revision: 0,
  host_api_ready: true, persistence_ready: true, playback_ready: true, window_controls_ready: true,
  bootstrap_url: 'http://127.0.0.1:12345/bootstrap/' + 'a'.repeat(43)};

function fixture({inert = true, css = () => true, invoke = async () => valid, network, monotonic = false, wall} = {}) {
  // Records the virtual time the first startup failure became visible.
  let shown = '', failedAt;
  const listeners = {}, attributes = new Map(), status = {
    get textContent() { return shown; },
    set textContent(value) { shown = value; if (failedAt === undefined && /启动检查失败/u.test(value)) failedAt = now; },
  };
  const button = {disabled: false, addEventListener: (name, handler) => {listeners[name] = handler;},
    setAttribute: (key, value) => attributes.set(key, value), removeAttribute: key => attributes.delete(key)};
  let destination, now = 0;
  const timers = new Map();
  const context = vm.createContext({URL, AbortController, crypto: {getRandomValues() {}}, ResizeObserver: function () {}, Element: {prototype: {getAnimations() {}}}, CSS: {supports: css},
    Date: {now: () => wall ? wall(now) : now},
    ...(monotonic ? {performance: {now: () => now}} : {}),
    setTimeout(callback, delay) {
      const at = now + delay;
      const handle = setImmediate(() => { timers.delete(handle); now = at; callback(); });
      timers.set(handle, at);
      return handle;
    },
    clearTimeout(handle) { clearImmediate(handle); timers.delete(handle); },
    navigator: {userAgent: 'Fixture: no Android/device acceptance'},
    document: {getElementById: id => id === 'bootstrap-status' ? status : id === 'webview-diagnostics' ? button : null,
      documentElement: {getAttribute: () => null}, createElement: () => inert ? {inert: false} : {}},
    window: {isSecureContext: true, __TAURI__: invoke ? {core: {invoke}} : undefined,
      ...(network ? {BilikaraStartupNetwork: network} : {}), location: {replace: url => {destination = url;}}}});
  return {context, button, status, attributes, click: () => listeners.click(), destination: () => destination,
    elapsed: () => now, failedAt: () => failedAt, async settle() {
      do { await new Promise(resolve => setImmediate(resolve)); } while (timers.size);
    }};
}

for (const [label, options] of [
  ['inert', {inert: false}],
  ...['selector(:has(*))', 'height: 100dvh', 'color: color-mix(in srgb, black, white)']
    .map(rule => [rule, {css: value => value !== rule}]),
]) test(`full Android bootstrap and native diagnostic probe reject missing ${label}`, async () => {
  const f = fixture(options);
  await vm.runInContext(bootstrap, f.context);
  assert.equal(f.destination(), undefined);
  assert.match(f.status.textContent, /Chromium 111.*兼容性自检/u);
  assert.match(f.status.textContent, /标准模式/u);
  assert.match(f.status.textContent, /进入兼容模式/u);
  assert.doesNotMatch(f.status.textContent, /latest|legacy/u);
  const report = JSON.parse(vm.runInContext(probe, f.context));
  assert.equal(report.missing.length, 1);
});

test('diagnosis remains clickable when startup is blocked; duplicate activation and errors recover', async () => {
  let resolve, reject, calls = 0;
  const f = fixture({inert: false, invoke(name) {
    assert.equal(name, 'android_webview_diagnostics'); calls++;
    return new Promise((ok, bad) => {resolve = ok; reject = bad;});
  }});
  await vm.runInContext(bootstrap, f.context);
  assert.equal(calls, 1, 'blocked startup automatically opens diagnostics');
  resolve(); await Promise.resolve(); calls = 0;
  const first = f.click();
  assert.equal(f.button.disabled, true); assert.equal(f.attributes.get('aria-busy'), 'true');
  await f.click(); assert.equal(calls, 1);
  resolve(); await first;
  assert.equal(f.button.disabled, false); assert.equal(f.attributes.has('aria-busy'), false);
  const second = f.click(); reject(new Error('native fixture failure')); await second;
  assert.match(f.status.textContent, /native fixture failure/u);
  assert.equal(f.button.disabled, false); assert.equal(f.attributes.has('aria-busy'), false);
});

test('working frontend primitives do not conceal an unavailable native bridge', async () => {
  const f = fixture({invoke: async () => ({...valid, window_controls_ready: false})});
  await vm.runInContext(bootstrap, f.context);
  assert.ok(f.elapsed() >= 5000 && f.elapsed() < 5150, 'poll until the five-second deadline');
  assert.equal(f.destination(), undefined);
  assert.match(f.status.textContent, /没能连上应用里的 Host。/u);
});

test('supported capability fixture proceeds through the existing authenticated bootstrap', async () => {
  const f = fixture(); await vm.runInContext(bootstrap, f.context);
  assert.equal(f.destination(), valid.bootstrap_url);
  assert.equal(JSON.parse(vm.runInContext(probe, f.context)).missing.length, 0);
});

for (const [launch, pendingReplies] of [['cold launch', 1], ['return from Remote', 6]]) {
  test(`${launch} waits for native setup and then the origin-scoped bridge`, async () => {
    let calls = 0;
    const f = fixture({invoke: async name => {
      assert.equal(name, 'android_alpha_status');
      if (++calls <= pendingReplies) throw 'android_bootstrap_pending';
      return {...valid, window_controls_ready: calls > pendingReplies + 1};
    }});
    await vm.runInContext(bootstrap, f.context);
    assert.equal(calls, pendingReplies + 2);
    assert.equal(f.destination(), valid.bootstrap_url);
  });
}

// Inferred cause: wry reports an IPC's origin from the URL its WebViewClient
// records in onPageStarted on the main thread (initially about:blank). A first
// invoke sent earlier looks non-local and the local-only ACL rejects it. Only
// such a rejection is retried, a bounded number of times; a real ACL error
// (local origin, missing command, other command, or a rejection after the
// native listener reported a local origin) is shown at once without asking
// about a VPN.
const RELEASE = 'Command android_alpha_status not allowed by ACL';
const UNRECORDED = 'android_alpha_status not allowed on window "main", webview "main", URL: about:blank\n\nallowed on: ...';
const LOCAL = 'android_alpha_status not allowed on window "main", webview "main", URL: local\n\nallowed on: ...';
const MISSING = 'android_alpha_status not allowed. Command not found';
// The native startup listener: answers only "vpn" and "origin" queries; any
// other message is a test failure. `staleOrigin` first delivers a late answer
// to an earlier origin query while the VPN query is waiting.
// Messages are only recorded here: the page catches exceptions thrown by
// postMessage, so the allow-list is checked after each test instead.
const ports = [];
afterEach(() => {
  for (const port of ports.splice(0)) {
    for (const message of port.asked) assert.ok(message === 'vpn' || message === 'origin', `unexpected native query ${message}`);
  }
});
function nativePort({vpn = false, origins = [], reply = true, staleOrigin = false} = {}) {
  const port = {asked: [], postMessage(message) {
    port.asked.push(message);
    if (message !== 'vpn' && message !== 'origin') return;
    if (!reply) return;
    const deliver = body => port.onmessage && port.onmessage({data: JSON.stringify(body)});
    const body = message === 'vpn' ? {vpn} : {origin: origins.length > 1 ? origins.shift() : origins[0]};
    setImmediate(() => {
      if (message === 'vpn' && staleOrigin) deliver({origin: 'pending'});
      deliver(body);
    });
  }};
  ports.push(port);
  return port;
}
const asked = (port, name) => port.asked.filter(message => message === name).length;
const vpnGuidance = /关闭 VPN.*分应用代理.*重新打开 bilikara/u;
function rejecting(errors, then = valid) {
  let calls = 0;
  const invoke = async name => {
    assert.equal(name, 'android_alpha_status');
    if (++calls > 1000) throw 'runaway';
    if (calls <= errors.length) throw errors[calls - 1];
    if (then instanceof Error || typeof then === 'string') throw then;
    return then;
  };
  return {invoke, calls: () => calls};
}

test('a not-yet-recorded origin is retried until the startup check succeeds', async () => {
  for (const errors of [[RELEASE, RELEASE], [UNRECORDED, UNRECORDED]]) {
    const read = rejecting(errors);
    const network = nativePort({origins: ['pending']});
    const f = fixture({invoke: read.invoke, network});
    await vm.runInContext(bootstrap, f.context);
    assert.equal(read.calls(), 3);
    assert.equal(f.destination(), valid.bootstrap_url);
    assert.equal(asked(network, 'vpn'), 0);
    assert.equal(f.failedAt(), undefined);
  }
});

test('a real ACL error is shown at once and never suggests a VPN', async () => {
  for (const error of [LOCAL, MISSING, 'Command other_command not allowed by ACL',
    'Command android_alpha_status_extra not allowed by ACL']) {
    const read = rejecting([], error);
    const network = nativePort({vpn: true, origins: ['pending']});
    const f = fixture({invoke: read.invoke, network});
    await vm.runInContext(bootstrap, f.context);
    assert.equal(read.calls(), 1, error);
    assert.equal(f.elapsed(), 0, error);
    assert.deepEqual(network.asked, [], error);
    assert.equal(f.destination(), undefined, error);
    assert.doesNotMatch(f.status.textContent, vpnGuidance);
    assert.doesNotMatch(f.status.textContent, /初始化超时/u);
  }
  // Release builds drop the reason: once wry has recorded the page as local,
  // the next request carries the local origin, so its rejection is final.
  const read = rejecting([], RELEASE);
  const network = nativePort({vpn: true, origins: ['local']});
  const f = fixture({invoke: read.invoke, network});
  await vm.runInContext(bootstrap, f.context);
  assert.equal(read.calls(), 2);
  assert.deepEqual(network.asked, ['origin']);
  assert.equal(f.destination(), undefined);
  assert.match(f.status.textContent, /android_alpha_status not allowed by ACL/u);
  assert.doesNotMatch(f.status.textContent, vpnGuidance);
  assert.doesNotMatch(f.status.textContent, /初始化超时/u);
});

// Was: a persisting rejection waited the full 12 s. With the retry limit it
// now stops after 21 calls, inside the deadline; the outcome checks are kept.
test('a persisting origin rejection is bounded, never navigates and is not a timeout', async () => {
  for (const network of [nativePort({origins: ['pending']}), undefined]) {
    const read = rejecting([], RELEASE);
    const f = fixture({invoke: read.invoke, network});
    await vm.runInContext(bootstrap, f.context);
    assert.equal(read.calls(), 21);
    assert.ok(f.elapsed() < 12000);
    assert.equal(f.destination(), undefined);
    assert.match(f.status.textContent, /android_alpha_status not allowed by ACL/u);
    assert.doesNotMatch(f.status.textContent, /初始化超时/u);
  }
  // The retries keep the shared backoff: 50, 100, 200, 400 ms, then 500 ms
  // apart, so 21 immediate rejections end at 8750 ms, not in a burst.
  let f;
  const times = [];
  f = fixture({invoke: async () => { times.push(f.elapsed()); throw RELEASE; }});
  await vm.runInContext(bootstrap, f.context);
  assert.deepEqual(times, [0, 50, 150, 350, 750, ...Array.from({length: 16}, (_, i) => 1250 + 500 * i)]);
  assert.equal(f.elapsed(), 8750);
  // The wall clock running backwards neither stretches the setup deadline
  // nor lets the retries run without end.
  for (const errors of [[], ['android_bootstrap_pending']]) {
    const pending = rejecting([], errors.length ? errors[0] : RELEASE);
    const g = fixture({invoke: pending.invoke, monotonic: true, wall: now => -now});
    await vm.runInContext(bootstrap, g.context);
    assert.ok(pending.calls() <= 40, String(pending.calls()));
    assert.ok(g.elapsed() <= 12000);
    assert.equal(g.destination(), undefined);
  }
});

test('the origin query cannot push the first visible error past the deadline', async () => {
  // Pending until 11.7 s (the read at 11.75 s is rejected, 250 ms before the
  // deadline); the listener never answers the origin query.
  let f;
  const invoke = async () => {
    if (f.elapsed() < 11700) throw 'android_bootstrap_pending';
    throw RELEASE;
  };
  const network = nativePort({reply: false});
  f = fixture({invoke, network, monotonic: true});
  await vm.runInContext(bootstrap, f.context);
  assert.ok(f.failedAt() !== undefined && f.failedAt() <= 12000, String(f.failedAt()));
  assert.equal(f.destination(), undefined);
  assert.match(f.status.textContent, /android_alpha_status not allowed by ACL/u);
  assert.doesNotMatch(f.status.textContent, /初始化超时/u);
});

test('the VPN guidance replaces the shown error only for a confirmed VPN', async () => {
  for (const staleOrigin of [false, true]) {
    const network = nativePort({vpn: true, origins: ['pending'], staleOrigin});
    const withVpn = fixture({invoke: rejecting([], RELEASE).invoke, network});
    await vm.runInContext(bootstrap, withVpn.context);
    assert.equal(asked(network, 'vpn'), 1);
    assert.match(withVpn.status.textContent, vpnGuidance, `late origin reply: ${staleOrigin}`);
    assert.match(withVpn.status.textContent, /not allowed by ACL/u, 'the original error stays visible');
    assert.equal(withVpn.destination(), undefined);
  }
  for (const network of [nativePort({vpn: false, origins: ['pending']}), nativePort({reply: false}), undefined]) {
    const plain = fixture({invoke: rejecting([], RELEASE).invoke, network});
    await vm.runInContext(bootstrap, plain.context);
    if (network) assert.equal(asked(network, 'vpn'), 1);
    assert.match(plain.status.textContent, /android_alpha_status not allowed by ACL/u);
    assert.doesNotMatch(plain.status.textContent, vpnGuidance);
  }
  const noIpc = fixture({invoke: null, network: nativePort({vpn: true})});
  await vm.runInContext(bootstrap, noIpc.context);
  assert.deepEqual(noIpc.context.window.BilikaraStartupNetwork.asked, ['vpn']);
  assert.match(noIpc.status.textContent, vpnGuidance);
  assert.doesNotMatch(noIpc.status.textContent, /请在 bilikara Android 应用中打开/u, 'no untranslated detail');
  const unrelated = fixture({invoke: async () => { throw 'checkpoint unreadable'; }, network: nativePort({vpn: true})});
  await vm.runInContext(bootstrap, unrelated.context);
  assert.deepEqual(unrelated.context.window.BilikaraStartupNetwork.asked, []);
  assert.match(unrelated.status.textContent, /checkpoint unreadable/u);
  assert.doesNotMatch(unrelated.status.textContent, vpnGuidance);
});

test('compatibility-mode startup gives the same VPN guidance', async () => {
  let hostCalls = 0;
  const f = fixture({inert: false, network: nativePort({vpn: true, origins: ['pending']}), invoke(name) {
    if (name === 'android_webview_diagnostics') return Promise.resolve();
    hostCalls++;
    return Promise.reject(RELEASE);
  }});
  await vm.runInContext(bootstrap, f.context);
  assert.equal(f.context.window.bilikaraStartLegacy(), true);
  await f.settle();
  for (let i = 0; i < 5; i++) await new Promise(resolve => setImmediate(resolve));
  assert.equal(hostCalls, 21);
  assert.match(f.status.textContent, vpnGuidance);
});

test('startup reports a persistent setup timeout and preserves terminal native errors', async () => {
  const delayed = fixture({invoke: async () => { throw 'android_bootstrap_pending'; }});
  await vm.runInContext(bootstrap, delayed.context);
  assert.equal(delayed.elapsed(), 12000);
  assert.equal(delayed.destination(), undefined);
  assert.match(delayed.status.textContent, /启动用时太久，没有完成/u);
  const stalled = fixture({invoke: () => new Promise(() => {})});
  await vm.runInContext(bootstrap, stalled.context);
  assert.equal(stalled.elapsed(), 12000);
  assert.equal(stalled.destination(), undefined);
  assert.match(stalled.status.textContent, /启动用时太久，没有完成/u);
  const broken = fixture({invoke: async () => { throw 'checkpoint unreadable'; }});
  await vm.runInContext(bootstrap, broken.context);
  assert.equal(broken.elapsed(), 0);
  assert.match(broken.status.textContent, /checkpoint unreadable/);
});

test('a failed Host start shows the shared translated text of its Rust code beside the raw facts', async () => {
  const {languages} = JSON.parse(readFileSync(new URL('../static/i18n.json', import.meta.url), 'utf8'));
  const startup = readFileSync(new URL('../rust-runtime/src/native_host/startup.rs', import.meta.url), 'utf8');
  const codes = new Set([...startup.matchAll(/=> "([a-z_]+)"/g)].map(match => match[1]));
  assert.ok(codes.has('native_storage_full') && codes.has('host_startup_failed'));
  for (const code of codes) {
    const error = code === 'mobile_start_already_attempted' ? code : `${code}: startup failed at StorageOpen`;
    const shown = [], f = fixture({invoke: async () => { throw error; }});
    f.context.window.BilikaraStartupCopy = {show: (...args) => shown.push(args)};
    await vm.runInContext(bootstrap, f.context);
    assert.equal(shown.length, 1, error);
    const [key, , failed, detail] = shown[0];
    assert.equal(key, `startup.ios.${code}`); assert.equal(failed, true);
    assert.equal(detail, ` [${error}]`);
    for (const [language, texts] of Object.entries(languages)) assert.ok(texts[key], `${language} ${key}`);
  }
});

test('legacy requires an explicit action, keeps authentication, and rejects duplicate startup', async () => {
  let complete, hostCalls = 0, diagnoses = 0;
  const f = fixture({inert: false, invoke(name) {
    if (name === 'android_webview_diagnostics') { diagnoses++; return Promise.resolve(); }
    assert.equal(name, 'android_alpha_status'); hostCalls++;
    return new Promise(resolve => { complete = resolve; });
  }});
  await vm.runInContext(bootstrap, f.context);
  assert.equal(diagnoses, 1); assert.equal(hostCalls, 0); assert.equal(f.destination(), undefined);
  assert.equal(f.context.window.bilikaraStartLegacy(), true);
  assert.equal(f.context.window.bilikaraStartLegacy(), false);
  assert.equal(hostCalls, 1);
  complete(valid); await new Promise(resolve => setImmediate(resolve));
  assert.equal(f.destination(), valid.bootstrap_url + '?webviewMode=legacy');
});

test('legacy cannot bypass native readiness or malformed bootstrap URLs', async () => {
  for (const result of [{...valid, window_controls_ready: false}, {...valid, persistence_ready: false},
    {...valid, bootstrap_url: 'https://untrusted.invalid/bootstrap/' + 'a'.repeat(43)}]) {
    const f = fixture({inert: false, invoke: async name => name === 'android_alpha_status' ? result : undefined});
    await vm.runInContext(bootstrap, f.context);
    f.context.window.bilikaraStartLegacy(); await f.settle();
    assert.equal(f.destination(), undefined); assert.match(f.status.textContent, /启动检查失败/u);
  }
});

test('native probe sees startup readiness after entry registration and separates unsafe context',async()=>{
  const f=fixture({inert:false});
  assert.equal(JSON.parse(vm.runInContext(probe,f.context)).resources_ready,false);
  await vm.runInContext(bootstrap,f.context);
  const ready=JSON.parse(vm.runInContext(probe,f.context));
  assert.equal(ready.legacy_entry,true);assert.equal(ready.resources_ready,true);
  assert.deepEqual(ready.legacy_missing,[]);
  f.context.window.isSecureContext=false;
  assert.ok(JSON.parse(vm.runInContext(probe,f.context)).legacy_missing.includes('secure context'));
  f.context.window.bilikaraStartLegacy();await new Promise(resolve=>setImmediate(resolve));
  assert.equal(f.destination(),undefined);
  assert.match(f.status.textContent,/缺少启动需要的功能/u);
  assert.doesNotMatch(native,/versionName\?\.substringBefore/u,'OEM provider package versions are diagnostics only');
});

for(const missing of ['Web Crypto','ResizeObserver','URL','Number.isSafeInteger','secure context'])test(`standard and legacy startup require measured ${missing}`,async()=>{
  const f=fixture();
  if(missing==='Web Crypto')f.context.crypto.getRandomValues=undefined;
  if(missing==='ResizeObserver')f.context.ResizeObserver=undefined;
  if(missing==='URL')f.context.URL=undefined;
  if(missing==='Number.isSafeInteger')vm.runInContext('Number.isSafeInteger=undefined',f.context);
  if(missing==='secure context')f.context.window.isSecureContext=false;
  await vm.runInContext(bootstrap,f.context);
  assert.equal(f.destination(),undefined);
  assert.match(f.status.textContent,/缺少启动需要的功能/u);
  const report=JSON.parse(vm.runInContext(probe,f.context));
  assert.ok(report.missing.includes(missing));assert.ok(report.legacy_missing.includes(missing));
});
