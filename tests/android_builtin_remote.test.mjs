// The Android App's bundled Remote: reply classification, the one-time fallback
// to the Host-provided page, and the App/Gradle wiring that serves it.
import assert from 'node:assert/strict';
import test from 'node:test';
import {readFileSync, readdirSync} from 'node:fs';
import vm from 'node:vm';
import {webcrypto} from 'node:crypto';

const source = readFileSync(new URL('../static/remote-builtin.js', import.meta.url), 'utf8');
const java = new URL('../src-tauri/gen/android/app/src/main/java/com/bilikara/app/', import.meta.url);
const repository = new URL('../', import.meta.url);
const read = (name, base = java) => readFileSync(new URL(name, base), 'utf8');
const repo = name => read(name, repository);

function json(value, status = 200, headers = {}) {
  return new Response(JSON.stringify(value), {status, headers: {'Content-Type': 'application/json', ...headers}});
}
const state = {ok: true, data: {playlist: [], player_settings: {}, revision: 1}};

function load({marker = true, attributes = {}, transport, bridge, fetchImpl, diagnostics} = {}) {
  const storage = new Map(), session = new Map(), listeners = {}, windowListeners = {}, posted = [];
  const element = {
    getAttribute: name => name === 'data-remote-builtin' ? (marker ? 'android' : null) : (attributes[name] ?? null),
  };
  const document = {
    documentElement: element,
    body: {appendChild(node) { posted.push(['overlay', node.textContent]); }},
    getElementById: () => null,
    createElement: () => ({setAttribute() {}, style: {}}),
    addEventListener: (type, listener) => { listeners[type] = listener; },
  };
  const context = {
    URL, Response, Promise, JSON, String, Object, Array, Date, AbortController, console, isFinite, setTimeout, clearTimeout,
    document, location: {href: 'http://10.0.0.2:8000/remote'},
    localStorage: {setItem: (key, value) => storage.set(key, value)},
    sessionStorage: {setItem: (key, value) => session.set(key, value)},
    fetch: fetchImpl || (async () => json(state)),
    EventSource: function EventSource() {},
    addEventListener: (type, listener) => { windowListeners[type] = listener; },
    BilikaraRemoteTransport: transport,
    BilikaraInternetRemoteDiagnostics: diagnostics,
    BilikaraRemoteMode: bridge === undefined ? {postMessage: raw => posted.push(JSON.parse(raw))} : bridge,
  };
  context.globalThis = context;
  vm.runInNewContext(source, context);
  return {context, storage, session, listeners, windowListeners, posted, api: context.BilikaraRemoteBuiltin};
}

// A scripted Host: each call consumes the next reply for that "METHOD path".
function host(script) {
  const calls = [];
  const fetchImpl = async (input, init = {}) => {
    const url = new URL(typeof input === 'string' ? input : input.url, 'http://10.0.0.2:8000/remote');
    const key = `${(init.method || 'GET').toUpperCase()} ${url.pathname}`;
    calls.push(key);
    const queue = script[key];
    const reply = Array.isArray(queue) ? (queue.length > 1 ? queue.shift() : queue[0]) : queue;
    if (reply === undefined) return json({ok: true, data: {}});
    if (reply instanceof Error) throw reply;
    return typeof reply === 'function' ? reply() : reply.clone();
  };
  return {fetchImpl, calls};
}
function controller(script, {internet = false} = {}) {
  const scripted = host(script), reports = [];
  const {api} = load({marker: false});
  const instance = api.createController({fetch: scripted.fetchImpl, base: 'http://10.0.0.2:8000/remote',
    internet: () => internet, report: path => reports.push(path)});
  return {instance, reports, calls: scripted.calls};
}
const settle = () => new Promise(resolve => setTimeout(resolve, 0));

test('replies are ok, transient or absent; business and identity errors keep the feature', () => {
  const {api} = load({marker: false});
  for (const status of [200, 204, 400, 401, 403, 409, 422]) assert.equal(api.classifyStatus(status), 'ok', status);
  for (const status of [0, 408, 425, 429, 500, 502, 503, 504]) assert.equal(api.classifyStatus(status), 'transient', status);
  for (const status of [404, 405, 501]) assert.equal(api.classifyStatus(status), 'absent', status);
  assert.equal(api.isState(state), true);
  // The Internet transport's local projection reports state_revision only.
  assert.equal(api.isState({ok: true, data: {playlist: [], player_settings: {}, state_revision: 7}}), true);
  for (const value of [{ok: false, data: state.data}, {ok: true, data: {player_settings: {}, revision: 1}},
    {ok: true, data: {playlist: [], revision: 1}}, {ok: true, data: {playlist: [], player_settings: {}}},
    {ok: true, data: {playlist: [], player_settings: {}, revision: '1'}},
    {ok: true, data: {playlist: [], player_settings: {}, state_revision: -1}}, null]) {
    assert.equal(api.isState(value), false, JSON.stringify(value));
  }
});

test('a missing optional read answers empty and an optional action says it is unavailable', async () => {
  const {instance, reports, calls} = controller({
    'GET /api/gatcha/browse': json({ok: false, code: 'not_found'}, 404),
    'GET /api/played-sessions': new Response('<html>', {status: 200}),
    'GET /api/gatcha/candidate': json({}, 501),
    'POST /api/gatcha/uids/add': json({ok: false, code: 'method'}, 405),
    'POST /api/rating/log': json({}, 501),
  });
  for (let i = 0; i < 2; i += 1) {
    const response = await instance.fetch('/api/gatcha/browse?uid=1');
    assert.equal(response.status, 200);
    assert.deepEqual(await response.json(), {ok: true, data: null}, 'consumers fall back to their own empty data');
  }
  assert.deepEqual(calls.filter(call => call === 'GET /api/gatcha/browse'), ['GET /api/gatcha/browse'], 'not asked again');
  assert.deepEqual(await (await instance.fetch('/api/played-sessions')).json(), {ok: true, data: []});
  const draw = await instance.fetch('/api/gatcha/candidate');
  assert.equal(draw.status, 404);
  assert.equal((await draw.json()).code, 'remote_feature_unavailable', 'a draw reports instead of an empty candidate');
  const add = await instance.fetch('/api/gatcha/uids/add', {method: 'POST'});
  assert.equal(add.status, 404);
  assert.equal((await add.json()).code, 'remote_feature_unavailable');
  assert.deepEqual(await (await instance.fetch('/api/rating/log', {method: 'POST'})).json(), {ok: true, data: {}});
  assert.deepEqual(reports, []);
});

test('a local video that has gone or a closed library leaves bundled search and requests usable', async () => {
  const body = JSON.stringify({local_video:{device_id:'host', file_id:'a'}, position:'tail'});
  for (const [method, route, init] of [['GET', '/api/local-videos/search'], ['POST', '/api/playlist/add', {body}]]) {
    const {instance, reports, calls} = controller({
      [method + ' ' + route]: [
        json({ok:false, code:'lan_disabled'}, 403),
        json({ok:false, code:'not_found'}, 404),
        json({ok:true, data:{}}),
      ],
    });
    const send = async () => (await instance.fetch(route, {method, ...init})).json();
    assert.equal((await send()).code, 'lan_disabled');
    assert.equal((await send()).code, 'not_found');
    assert.equal((await send()).ok, true);
    assert.equal(calls.length, 3);
    assert.deepEqual(reports, []);
  }
});

test('business 404 replies, media, ear monitoring and HEAD requests are never classified', async () => {
  const {instance, reports, calls} = controller({
    'GET /api/ear-monitor/tracks': [json({ok: false, code: 'not_current'}, 404), json({ok: true, data: {tracks: []}})],
    'HEAD /api/ear-monitor/audio/a': () => new Response(null, {status: 200}),
    'GET /api/gatcha/source': json({ok: false, code: 'session_not_found'}, 404),
    'GET /api/playlist/export': () => new Response('a,b', {status: 200}),
  });
  assert.equal((await instance.fetch('/api/ear-monitor/tracks?item_id=old')).status, 404);
  assert.equal((await instance.fetch('/api/ear-monitor/tracks?item_id=new')).status, 200, 'a song change does not disable tracks');
  const head = await instance.fetch('/api/ear-monitor/audio/a', {method: 'HEAD'});
  assert.equal(head.status, 200, 'a healthy media probe keeps its reply');
  const business = await instance.fetch('/api/gatcha/source');
  assert.equal((await business.json()).code, 'session_not_found');
  await instance.fetch('/api/gatcha/source');
  assert.equal(calls.filter(call => call === 'GET /api/gatcha/source').length, 2, 'a business 404 is not cached');
  assert.equal(await (await instance.fetch('/api/playlist/export')).text(), 'a,b');
  assert.equal(instance.isAbsent('GET', '/api/ear-monitor/tracks'), false);
  assert.deepEqual(reports, []);
});

test('network failures and busy Hosts are transient: unchanged replies, retries and no fallback', async () => {
  const {instance, reports} = controller({
    'GET /api/state': [new TypeError('Failed to fetch'), json({}, 503), json(state)],
    'POST /api/playlist/add': json({ok: false}, 502),
  });
  await assert.rejects(instance.fetch('/api/state'), TypeError);
  assert.equal((await instance.fetch('/api/state')).status, 503);
  assert.equal((await instance.fetch('/api/state')).status, 200);
  assert.equal((await instance.fetch('/api/playlist/add', {method: 'POST'})).status, 502);
  await settle();
  assert.deepEqual(reports, []);
  assert.equal(instance.fallbackSent(), false);
});

test('an absent core GET falls back only after a second absent reply', async () => {
  const confirmed = controller({'GET /api/state': [json({}, 404), json({}, 404)]});
  assert.equal((await confirmed.instance.fetch('/api/state')).status, 404, 'remote.js still sees the original reply');
  assert.deepEqual(confirmed.reports, ['/api/state']);
  assert.deepEqual(confirmed.calls, ['GET /api/state', 'GET /api/state']);
  const flaky = controller({'GET /api/state': [json({}, 404), new TypeError('offline'), json({}, 404), json(state)]});
  await flaky.instance.fetch('/api/state');
  assert.deepEqual(flaky.reports, []);
  await flaky.instance.fetch('/api/state');
  assert.deepEqual(flaky.reports, [], 'the Host answers its state again: not incompatible');
  const shape = controller({'GET /api/state': json({ok: true, data: {items: []}})});
  await shape.instance.fetch('/api/state');
  assert.deepEqual(shape.reports, ['/api/state']);
});

test('concurrent core checks confirm per path; a POST falls back on any Host answer; one fallback per page', async () => {
  // State recovers while identity is really missing: each keeps its own check.
  const mixed = controller({
    'GET /api/state': [json({}, 404), json(state)],
    'GET /api/remote-identity': [json({}, 404), json({}, 404)],
  });
  await Promise.all([mixed.instance.fetch('/api/state'), mixed.instance.fetch('/api/remote-identity')]);
  assert.deepEqual(mixed.reports, ['/api/remote-identity']);
  const lost = controller({'POST /api/playlist/add': json({}, 405), 'GET /api/state': [new TypeError('offline')]});
  await lost.instance.fetch('/api/playlist/add', {method: 'POST'});
  assert.deepEqual(lost.reports, [], 'without a Host answer the add failure stays local');
  const gone = controller({'POST /api/playlist/add': json({}, 404), 'GET /api/state': json({}, 404)});
  await gone.instance.fetch('/api/playlist/add', {method: 'POST'});
  assert.deepEqual(gone.reports, ['/api/playlist/add'], 'an absent state also confirms');
  const {instance, reports, calls} = controller({
    'POST /api/playlist/add': json({}, 404), 'POST /api/remote-identity/register': json({}, 501), 'GET /api/state': json(state),
  });
  await instance.fetch('/api/playlist/add', {method: 'POST'});
  const before = calls.length;
  await instance.fetch('/api/remote-identity/register', {method: 'POST'});
  await instance.fetch('/api/playlist/add', {method: 'POST'});
  assert.deepEqual(reports, ['/api/playlist/add']);
  assert.equal(calls.length, before + 2, 'no confirmation requests after the fallback');
});

test('a state stream the Host does not serve falls back after two probes; failures only retry', async () => {
  const missing = controller({'GET /api/events': [json({}, 404), json({}, 404)]});
  assert.equal(await missing.instance.eventsFailed('/api/events?client_id=a'), 'absent');
  assert.deepEqual(missing.reports, ['/api/events']);
  const busy = controller({'GET /api/events': [json({}, 404), json({}, 503)]});
  assert.equal(await busy.instance.eventsFailed('/api/events'), 'transient');
  assert.equal(await busy.instance.eventsFailed('/api/events'), 'skipped', 'probes are rate limited');
  assert.deepEqual(busy.reports, []);
  const page = controller({'GET /api/events': () => new Response('<html>', {status: 200, headers: {'Content-Type': 'text/html'}})});
  assert.equal(await page.instance.eventsFailed('/api/events'), 'absent', 'a success that is not an event stream');
  const stream = controller({'GET /api/events': () => new Response('', {status: 200, headers: {'Content-Type': 'text/event-stream'}})});
  assert.equal(await stream.instance.eventsFailed('/api/events'), 'ok');
});

test('an Internet Host that names an unknown operation is absent; channel failures are transient', async () => {
  const rejection = code => json({ok: false, code, error: 'x'}, 502);
  const {instance, reports, calls} = controller({
    'GET /api/stats/summary': rejection('not_found'),
    'GET /api/d1/browse': rejection('internet_remote_request_failed'),
    'POST /api/playlist/add': rejection('unsupported_operation'),
    'GET /api/state': json({ok: true, data: {playlist: [], player_settings: {}, state_revision: 3}}),
  }, {internet: true});
  assert.deepEqual(await (await instance.fetch('/api/stats/summary')).json(), {ok: true, data: null});
  assert.equal((await instance.fetch('/api/d1/browse')).status, 502);
  await instance.fetch('/api/d1/browse');
  assert.equal(calls.filter(call => call === 'GET /api/d1/browse').length, 2, 'a channel failure retries');
  await instance.fetch('/api/playlist/add', {method: 'POST'});
  assert.deepEqual(reports, ['/api/playlist/add']);
  // On a LAN Host a 502 never names an operation.
  const lan = controller({'GET /api/stats/summary': rejection('not_found')});
  assert.equal((await lan.instance.fetch('/api/stats/summary')).status, 502);
});

test('an Internet handshake falls back on a Host answer over open lanes or a second authenticated sync timeout', () => {
  const snapshot = (sync, failed, code = 'sync_failed', lanes = 'open') => ({failure_code: code,
    control_state: lanes, bulk_state: lanes, stages: [
      {stage: 'auth', elapsed_ms: 900}, {stage: 'sync', elapsed_ms: sync}, {stage: 'failed', elapsed_ms: failed}]});
  const fast = controller({});
  assert.equal(fast.instance.connectionFailed(snapshot(1000, 1400)), 'absent');
  assert.deepEqual(fast.reports, ['handshake:sync']);
  const rejected = controller({});
  assert.equal(rejected.instance.connectionFailed(snapshot(1000, 1200, 'protocol_error')), 'absent', 'a folded rejection code');
  const slow = controller({});
  // Just under the transport's 15-second request timeout is still a timeout.
  assert.equal(slow.instance.connectionFailed(snapshot(1000, 15999)), 'transient');
  assert.equal(slow.instance.connectionFailed({failure_code: 'ready'}), 'ignored', 'a ready room resets the count');
  assert.equal(slow.instance.connectionFailed(snapshot(1000, 21000)), 'transient');
  assert.equal(slow.instance.connectionFailed(snapshot(1000, 21000)), 'absent');
  assert.deepEqual(slow.reports, ['handshake:timeout']);
  const dropped = controller({});
  assert.equal(dropped.instance.connectionFailed(snapshot(1000, 1100, 'sync_failed', 'closed')), 'transient');
  assert.equal(dropped.instance.connectionFailed(snapshot(1000, 1100, 'protocol_error', 'closing')), 'transient');
  assert.deepEqual(dropped.reports, [], 'a dropped lane reconnects');
  const network = controller({});
  for (const code of ['transport_failed', 'wrong_password', 'auth_timeout', 'identity_conflict']) {
    assert.equal(network.instance.connectionFailed(snapshot(1000, 1100, code)), 'ignored', code);
  }
  assert.equal(network.instance.connectionFailed({failure_code: 'protocol_error', control_state: 'open', bulk_state: 'open',
    stages: [{stage: 'failed', elapsed_ms: 3}]}), 'ignored', 'no authenticated sync stage');
  assert.deepEqual(network.reports, []);
});

// The actual transport: auth.ok, its state/identity sync, fail() and the
// diagnostics snapshot, with a controllable clock and real window events.
function internetRoom() {
  const clock = {now: 1_000_000};
  class FakeDate extends Date { static now() { return clock.now; } }
  const events = new EventTarget();
  const lane = () => ({readyState: 'open', send() {}, close() { this.readyState = 'closed'; }});
  const posted = [];
  const sandbox = {fetch: async () => { throw Error('Unexpected network'); },
    location: {hash: '#room=fixture', origin: 'https://rtc.kevinx96.icu', pathname: '/remote', href: 'https://rtc.kevinx96.icu/remote#room=fixture'},
    history: {state: null, replaceState: () => {}},
    localStorage: {getItem: () => '', setItem: () => {}, removeItem: () => {}}, sessionStorage: {setItem: () => {}},
    URLSearchParams, URL, Response, Headers, queueMicrotask, isFinite, Date: FakeDate,
    setTimeout: () => 1, clearTimeout: () => {}, setInterval: () => 1, clearInterval: () => {}, navigator: {onLine: true},
    addEventListener: events.addEventListener.bind(events), removeEventListener: events.removeEventListener.bind(events),
    dispatchEvent: events.dispatchEvent.bind(events), Event, CustomEvent, crypto: webcrypto, TextEncoder, btoa,
    EventSource: function EventSource() {}, AbortController,
    document: {addEventListener: () => {}, visibilityState: 'visible',
      documentElement: {dataset: {}, getAttribute: name => name === 'data-remote-builtin' ? 'android' : null},
      getElementById: () => null, createElement: () => ({setAttribute() {}, style: {}}), body: {appendChild() {}}},
  };
  sandbox.BilikaraRemoteMode = {postMessage: raw => posted.push(JSON.parse(raw))};
  sandbox.globalThis = sandbox;
  vm.runInNewContext(repo('static/internet-remote-transport.js'), sandbox);
  vm.runInNewContext(repo('static/remote-transport-client.js').replace('})(globalThis);',
    'globalThis.roomTest={state,handleDataMessage,stub:fn=>{request=fn;}}; })(globalThis);'), sandbox);
  vm.runInNewContext(source, sandbox);
  const {state: transport, handleDataMessage, stub} = sandbox.roomTest;
  transport.identity = 'AVD';
  const classList = {add() {}, remove() {}};
  transport.overlay = {classList, querySelector: () => ({hidden: true, textContent: ''})};
  transport.connectButton = {disabled: true, dataset: {}, hasAttribute: () => false, setAttribute() {}, removeAttribute() {}};
  transport.control = lane();
  transport.bulk = lane();
  transport.diagnostic = sandbox.BilikaraInternetTransport.createConnectionDiagnostics();
  transport.diagnostic.channels({control: transport.control, bulk: transport.bulk});
  return {clock, transport, posted, stub, authorize: () => handleDataMessage({type: 'auth.ok'})};
}
const fallbacksOf = posted => posted.filter(message => message.action === 'fallback-host-page');

test('the real Internet handshake: an old Host rejecting state.get falls back; timeouts and dropped lanes do not', async () => {
  const snapshot = {state_epoch: 'e', revision: 1, session_generation: 1, session_user_edit_version: 0,
    playlist: [], player_settings: {}};
  // An older Host rejects the operation over open lanes (folded to protocol_error).
  for (const code of ['not_found', 'unsupported_operation']) {
    const room = internetRoom();
    room.stub(async kind => {
      room.clock.now += 150;
      if (kind === 'state.get') throw Object.assign(new Error('Unknown operation'), {code});
      return {};
    });
    room.authorize();
    await settle();
    assert.deepEqual(fallbacksOf(room.posted), [{action: 'fallback-host-page', reason: 'handshake:sync'}], code);
  }
  // One request timeout just under 15 s (with jitter) is not an answer.
  const slow = internetRoom();
  slow.stub(async kind => {
    if (kind !== 'state.get') return {};
    slow.clock.now += 14_999;
    throw new Error('Host 响应超时');
  });
  slow.authorize();
  await settle();
  assert.deepEqual(fallbacksOf(slow.posted), [], 'a single timeout retries');
  // A lane that drops after authentication reconnects instead.
  const dropped = internetRoom();
  dropped.stub(async kind => {
    if (kind !== 'state.get') return {};
    dropped.clock.now += 100;
    dropped.transport.control.readyState = 'closed';
    throw new Error('尚未连接 Host');
  });
  dropped.authorize();
  await settle();
  assert.deepEqual(fallbacksOf(dropped.posted), [], 'a dropped lane is not incompatibility');
  // A healthy Host completes the handshake.
  const healthy = internetRoom();
  healthy.stub(async kind => kind === 'state.get' ? {data: {state: snapshot}} : {data: {name: 'AVD', state: snapshot}});
  healthy.authorize();
  await settle();
  await settle();
  assert.equal(healthy.transport.sessionReady, true);
  assert.deepEqual(fallbacksOf(healthy.posted), []);
});

test('the real Internet transport projection keeps a healthy room in the bundled page', async () => {
  const sandbox = {fetch: async () => { throw Error('Unexpected network'); },
    location: {hash: '#room=fixture', origin: 'https://rtc.kevinx96.icu', pathname: '/remote', href: 'https://rtc.kevinx96.icu/remote#room=fixture'},
    history: {state: null, replaceState: () => {}},
    localStorage: {getItem: () => '', setItem: () => {}, removeItem: () => {}}, sessionStorage: {setItem: () => {}},
    URLSearchParams, URL, Response, Headers, queueMicrotask, isFinite,
    setTimeout: () => 1, clearTimeout: () => {}, clearInterval: () => {}, navigator: {onLine: true},
    addEventListener: () => {}, dispatchEvent: () => {}, Event: class {}, crypto: webcrypto, TextEncoder, btoa,
    EventSource: function EventSource() {}, AbortController,
    document: {addEventListener: () => {}, documentElement: {dataset: {}, getAttribute: name => name === 'data-remote-builtin' ? 'android' : null},
      getElementById: () => null, createElement: () => ({setAttribute() {}, style: {}}), body: {appendChild() {}}},
  };
  const posted = [];
  sandbox.BilikaraRemoteMode = {postMessage: raw => posted.push(JSON.parse(raw))};
  sandbox.globalThis = sandbox;
  vm.runInNewContext(repo('static/internet-remote-transport.js'), sandbox);
  vm.runInNewContext(repo('static/remote-transport-client.js').replace('})(globalThis);',
    'globalThis.transportTest={state,stub:fn=>{request=fn;}}; })(globalThis);'), sandbox);
  vm.runInNewContext(source, sandbox);
  const {state: transport, stub} = sandbox.transportTest;
  transport.authorized = true;
  const snapshot = {state_epoch: 'e', revision: 4, session_generation: 1, playlist: [{id: 'a'}], player_settings: {volume: 1}};
  stub(async kind => {
    if (kind === 'state.get') return {data: {state: snapshot}};
    throw Object.assign(new Error('Unknown operation'), {code: 'not_found'});
  });
  assert.equal(sandbox.BilikaraRemoteTransport.mode, 'internet');
  const reply = await sandbox.fetch('/api/state');
  const body = await reply.json();
  assert.equal(reply.status, 200);
  assert.ok(Number.isFinite(body.data.state_revision), JSON.stringify(body.data.state_revision));
  assert.equal(body.data.revision, undefined, 'the projection reports state_revision only');
  await settle();
  assert.deepEqual(posted, [], 'a healthy public room does not fall back');
  const stats = await sandbox.fetch('/api/stats/summary?range=all');
  assert.deepEqual(await stats.json(), {ok: true, data: null}, 'an unknown operation on this Host reads empty');
  assert.deepEqual(posted, []);
});

test('the classifier is inert without the App marker and wires the bundled page with it', async () => {
  const inert = load({marker: false});
  assert.equal(inert.api.controller, null);
  assert.equal(inert.storage.size, 0);
  const scripted = host({'GET /api/state': [json({}, 404), json({}, 404)]});
  const page = load({attributes: {'data-app-theme': 'dark', 'data-app-language': 'ja'}, fetchImpl: scripted.fetchImpl});
  assert.deepEqual([...page.storage], [['bilikara.ui.theme', 'dark'], ['bilikara.ui.language', 'ja']]);
  assert.notEqual(page.context.EventSource.name, 'EventSource', 'LAN events are observed');
  await page.context.fetch('/api/state');
  await settle();
  assert.deepEqual(page.posted.filter(item => item.action), [{action: 'fallback-host-page', reason: '/api/state'}]);
  assert.ok(page.posted.some(item => item[0] === 'overlay'), 'the page shows its switching status');
  assert.equal(page.session.size, 0, 'a LAN fallback keeps no password');
  const other = host({});
  const passthrough = load({fetchImpl: other.fetchImpl});
  await passthrough.context.fetch('/i18n.json');
  await passthrough.context.fetch('https://rtc.kevinx96.icu/api/state');
  assert.deepEqual(other.calls, ['GET /i18n.json', 'GET /api/state']);
});

test('a public room writes the submitted password to session storage only when it falls back', async () => {
  const snapshot = {failure_code: 'sync_failed', control_state: 'open', bulk_state: 'open',
    stages: [{stage: 'sync', elapsed_ms: 1000}, {stage: 'failed', elapsed_ms: 1200}]};
  const page = load({transport: {mode: 'internet'}, diagnostics: {getSnapshot: () => snapshot}});
  assert.equal(page.context.EventSource.name, 'EventSource', 'the Internet transport owns its state source');
  const input = {value: 'secret-1', form: {}};
  page.context.document.getElementById = id => id === 'internet-join-password' ? input : null;
  page.listeners.submit({target: {}});
  page.listeners.submit({target: input.form});
  input.value = 'x';
  page.listeners.submit({target: input.form});
  assert.equal(page.session.size, 0, 'nothing is stored while the room works');
  page.windowListeners['remote-connection-failed']();
  assert.deepEqual([...page.session], [['bilikara.builtinRemote.roomPassword', 'secret-1']]);
  assert.deepEqual(page.posted.filter(item => item.action), [{action: 'fallback-host-page', reason: 'handshake:sync'}]);
});

test('a public room page asks the App for its camera permission with an id-bound reply; LAN pages do not', async () => {
  const sent = [];
  const bridge = {postMessage: raw => sent.push(JSON.parse(raw))};
  const camera = load({transport: {mode: 'internet'}, bridge}).context.BilikaraRemoteCamera;
  assert.equal(typeof camera.requestCameraPermission, 'function');
  const asking = camera.requestCameraPermission();
  assert.equal(sent.length, 1);
  assert.equal(sent[0].action, 'camera-permission');
  assert.match(sent[0].id, /^[A-Za-z0-9_-]{1,32}$/);
  // Unrelated or malformed replies are ignored; the matching id settles the request.
  bridge.onmessage({data: JSON.stringify({id: 'other', ok: true, data: {state: 'blocked'}})});
  bridge.onmessage({data: 'not json'});
  bridge.onmessage({data: JSON.stringify({id: sent[0].id, ok: true, data: {state: 'granted'}})});
  assert.equal((await asking).state, 'granted');
  const settings = camera.openAppSettings();
  assert.equal(sent[1].action, 'open-app-settings');
  assert.notEqual(sent[1].id, sent[0].id);
  bridge.onmessage({data: JSON.stringify({id: sent[1].id, ok: false, code: 'app_settings_unavailable'})});
  await assert.rejects(settings, error => error.code === 'app_settings_unavailable');
  const busy = camera.requestCameraPermission();
  bridge.onmessage({data: JSON.stringify({id: sent[2].id, ok: false, code: 'permission_request_busy'})});
  await assert.rejects(busy, error => error.code === 'permission_request_busy');
  // Within the App's 100-character channel limit.
  for (const message of sent) assert.ok(JSON.stringify(message).length <= 100);
  assert.equal(load({transport: {mode: 'lan'}}).context.BilikaraRemoteCamera, undefined);
  assert.equal(load({marker: false, transport: {mode: 'internet'}}).context.BilikaraRemoteCamera, undefined);
  assert.equal(load({transport: {mode: 'internet'}, bridge: null}).context.BilikaraRemoteCamera, undefined);
});

test('every native dialog wears the page panel and its action roles, not Material stock colours', () => {
  const dialogs = readdirSync(java).map(name => read(name))
    .filter(source => source.includes('AlertDialog.Builder('));
  assert.equal(dialogs.length, 2, 'leaving the Remote and the WebView diagnosis');
  for (const source of dialogs) assert.equal(source.split('AlertDialog.Builder(').length,
    source.replace('fun AlertDialog.paintPanel(', '').split('paintPanel(').length);
  const css = repo('static/remote.css'), kotlin = read('RemoteBuiltin.kt');
  for (const ink of ['1D1A18', 'F6F1EB', 'F0F4F8']) {
    assert.ok(kotlin.includes(`0xFF${ink}`) && css.toUpperCase().includes(`--INK: #${ink}`), `the page's ink ${ink}`);
  }
});

test('the App serves one page from one source, from the public sync list, and falls back once per session', () => {
  const gradle = repo('src-tauri/gen/android/app/remote-builtin.gradle.kts');
  assert.ok(gradle.includes('scripts/sync_internet_remote_assets.ps1'));
  assert.ok(gradle.includes('"remote-builtin.js"') && gradle.includes('pic/'));
  assert.ok(gradle.includes('Unsafe bundled Remote asset name'));
  assert.ok(repo('src-tauri/gen/android/app/build.gradle.kts').includes('apply(from = "remote-builtin.gradle.kts")'));
  const activity = read('RemoteModeActivity.kt');
  const hook = activity.slice(activity.indexOf('override fun shouldInterceptRequest')).split('override fun')[1];
  assert.ok(hook.indexOf('builtinResponse(request)') < hook.indexOf('target.allowsDocument'));
  // Sub-resources follow the main document's source: no mixed page.
  assert.match(activity, /documentGate\.mainFrame\(served != null\)[\s\S]{0,200}if \(documentGate\.bundled\) builtinAsset\(request\) else null/);
  assert.match(activity, /ANSWERED_WITHOUT_COOKIE -> return RemoteBuiltin\.Probe\.HOST_PAGE/);
  assert.match(activity, /if \(!builtin \|\| fellBack \|\| exiting \|\| page !== view\) return\s+fellBack = true/);
  assert.match(activity, /builtin = false[\s\S]{0,400}location\.reload\(\)[\s\S]{0,40}else view\.loadUrl\(target\.entry\)/,
    'a public fallback restores the invitation and reloads; a LAN fallback loads its entry');
  assert.match(activity, /action == "fallback-host-page"/);
  assert.ok(activity.includes('openConnection(java.net.Proxy.NO_PROXY)'));
  const restart = read('RemoteModeRestart.kt');
  assert.ok(restart.includes('intent.getStringExtra("theme")') && restart.includes('.putExtra("theme", theme)'),
    'the :restart window takes its theme from the Intent');
  assert.ok(read('RemoteBuiltin.kt').includes('"<script src=\\"/remote.js\\" defer></script>"'));
  assert.ok(!repo('static/remote.html').includes('remote-builtin.js'));
  assert.ok(!repo('scripts/sync_internet_remote_assets.ps1').includes('remote-builtin.js'));
});
