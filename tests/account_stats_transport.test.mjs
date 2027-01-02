// Protocol mapping for the internet Remote: the negotiated stats.summary.v2
// operation, the stats_v2 capability projection and the contract error codes.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {webcrypto} from 'node:crypto';
import path from 'node:path';
import test from 'node:test';
import vm from 'node:vm';
import {root} from './desktop_construction_support.mjs';
import spec from './fixtures/account_stats_v2/contract.json' with {type: 'json'};
import states from './fixtures/account_stats_v2/states.json' with {type: 'json'};

const read = name => readFileSync(path.join(root, 'static', name), 'utf8');

function client() {
  const source = read('remote-transport-client.js').replace('})(globalThis);',
    'globalThis.adapter={state,resetPeer,createStateSource,localState,fetchInternet,publishState,lowLevel,handle:handleDataMessage,stub:fn=>{request=fn;}}; })(globalThis);');
  const sandbox = {
    fetch: async () => { throw new Error('Unexpected network request'); },
    location: {hash: '#room=fixture', origin: 'https://example.test', href: 'https://example.test/#room=fixture'},
    localStorage: {getItem: () => '', setItem: () => {}, removeItem: () => {}},
    URLSearchParams, URL, Response, Headers, queueMicrotask, setTimeout: () => 1, clearTimeout: () => {}, clearInterval: () => {},
    navigator: {onLine: true}, addEventListener: () => {}, dispatchEvent: () => {}, Event: class {},
    BilikaraInternetTransport: {randomBase64Url: () => 'fixture', Decoder: class {}},
    document: {addEventListener: () => {}, documentElement: {dataset: {}}},
    crypto: webcrypto, TextEncoder, btoa,
  };
  vm.runInNewContext(read('internet-remote-transport.js'), sandbox);
  sandbox.BilikaraInternetTransport.randomBase64Url = () => 'fixture';
  vm.runInNewContext(source, sandbox);
  sandbox.adapter.global = sandbox;
  return sandbox.adapter;
}

const snapshot = stats_v2 => ({state_epoch: 'epoch', revision: 1, session_generation: 1, player_settings: {},
  session_users: [], session_user_entries: [], capabilities: {stats: true, ...(stats_v2 ? {stats_v2} : {})}});

test('a public queue title never becomes a provider link or a track label', () => {
  const controls = {id:'opaque',display_title:'BV1234567890',bvid:'',cache_status:'ready',
    audio_variants:[{id:'p3_track_3',page:3,label:''}],selected_audio_variant_id:'p3_track_3'};
  const local = client().localState({...snapshot(),current_item:controls,playlist:[{...controls,id:'waiting'}]});
  for (const item of [local.current_item,local.playlist[0]]) {
    assert.equal(item.display_title,controls.display_title);
    assert.equal(item.original_url,'');
    assert.equal(item.resolved_url,'');
    assert.equal(item.audio_variants[0].label,'');
    assert.equal(item.audio_variants[0].page,3);
  }
});

test('the public Remote projects only the stats_v2 access fields', () => {
  const {localState} = client();
  const local = localState(snapshot({session: true, account: true, access_revision: '7', reason: 'signed_out', uid: '42', extra: 1}));
  assert.deepEqual(JSON.parse(JSON.stringify(local.capabilities.stats_v2)), {session: true, account: true, access_revision: '7'});
  const marked = localState(snapshot({session: true, account: true, access_revision: '7', session_revision: 's', account_revision: 'a'}));
  assert.deepEqual(JSON.parse(JSON.stringify(marked.capabilities.stats_v2)),
    {session: true, account: true, access_revision: '7', session_revision: 's', account_revision: 'a'});
  for (const {capabilities: {stats_v2}} of Object.values(states)) {
    assert.deepEqual(JSON.parse(JSON.stringify(localState(snapshot(stats_v2)).capabilities.stats_v2)), stats_v2);
  }
  // Without the account's mark the peer must see that it is missing.
  const unread = localState(snapshot({session: true, account: false, access_revision: '7', session_revision: 's', account_revision: null}));
  assert.ok(!unread.capabilities.stats_v2.account_revision);
  const plain = localState(snapshot({session: true, account: false, access_revision: '7', session_revision: 's'}));
  assert.deepEqual(Object.keys(plain.capabilities.stats_v2), ['session', 'account', 'access_revision', 'session_revision']);
  // A malformed mark stays present, so that it is not mistaken for a Host without marks.
  assert.equal(localState(snapshot({session: true, account: true, access_revision: '7', session_revision: 7})).capabilities.stats_v2.session_revision, '');
  assert.equal(localState(snapshot(null)).capabilities.stats_v2, undefined, 'an old Host has no scoped statistics');
  const odd = localState(snapshot({session: 'yes', account: 1, access_revision: 7}));
  assert.equal(odd.capabilities.stats_v2, undefined, 'malformed access is not projected');
});

test('a stream after a reconnection marks what the previous connection knew', async () => {
  const adapter = client(), {state, publishState, createStateSource, resetPeer} = adapter;
  const frames = async () => {
    const seen = [], source = createStateSource();
    for (const type of ['state', 'error']) source.addEventListener(type, event => seen.push(event));
    await new Promise(resolve => setImmediate(resolve));
    return seen;
  };
  const locks = [];
  adapter.global.BilikaraPlayStats = {confirm: fresh => locks.push(fresh)};
  state.authorized = true;
  publishState(snapshot({session: true, account: true, access_revision: '7'}));
  let [frame] = await frames();
  assert.ok(frame.type === 'state' && !frame.replayed);
  resetPeer();
  assert.deepEqual(locks, [false], 'the reset itself locks the account');
  // auth.ok has arrived, state.get has not been answered.
  state.authorized = true;
  const seen = await frames();
  assert.deepEqual(seen.map(e => [e.type, e.replayed]), [['state', true]], 'the queue is still repeated');
  publishState(snapshot({session: true, account: false, access_revision: '7'}));
  [frame] = (await frames()).slice(-1);
  assert.ok(!frame.replayed);
});

test('scoped summaries use stats.summary.v2 with the current access revision', async () => {
  const {state, fetchInternet, publishState, stub} = client();
  state.authorized = true;
  publishState(snapshot({session: true, account: true, access_revision: '7'}));
  const calls = [];
  stub(async (kind, body, lane) => { calls.push({kind, body: JSON.parse(JSON.stringify(body)), lane}); return {data: {schema: 2}}; });
  for (const query of ['?scope=session', '?scope=account&range=30d', '?scope=account&range=all&singer=profile-a']) {
    const response = await fetchInternet(spec.host.summary + query, {method: 'GET'});
    assert.equal(response.status, 200, query);
  }
  assert.deepEqual(calls, [
    {kind: spec.host.remote_op, body: {scope: 'session', access_revision: '7'}, lane: 'bulk'},
    {kind: spec.host.remote_op, body: {scope: 'account', range: '30d', access_revision: '7'}, lane: 'bulk'},
    {kind: spec.host.remote_op, body: {scope: 'account', range: 'all', singer: 'profile-a', access_revision: '7'}, lane: 'bulk'},
  ]);
});

test('contract error codes keep their HTTP status through the public transport', async () => {
  const {state, fetchInternet, publishState, stub} = client();
  state.authorized = true;
  publishState(snapshot({session: true, account: true, access_revision: '7'}));
  for (const [code, status] of Object.entries(spec.host.errors)) {
    stub(async () => { throw Object.assign(new Error(code), {code}); });
    const response = await fetchInternet(spec.host.summary + '?scope=account&range=all', {method: 'GET'});
    assert.equal(response.status, status, code);
    assert.equal((await response.json()).code, code);
  }
});

test('a v2 summary is a read-only Host request and Remote has no account settings', () => {
  assert.match(read('internet-remote-host.js'), /"stats\.summary\.v2"/);
  for (const file of ['remote.html', 'remote.js', 'remote-transport-client.js']) {
    const text = read(file);
    for (const forbidden of ['/api/user-sync', 'remote_account_records', 'remote-account-toggle', 'user-sync-now'])
      assert.ok(!text.includes(forbidden), `${file} must not offer ${forbidden}`);
  }
});

test('aborting a public stats request removes it at once and ignores its late reply', async () => {
  const adapter = client();
  const {state, fetchInternet, publishState} = adapter;
  state.authorized = true;
  publishState(snapshot({session: true, account: true, access_revision: '7'}));
  // A real request through an open bulk channel; only the socket is a fixture.
  const sent = [];
  state.bulk = {readyState: 'open', send: message => sent.push(message), bufferedAmount: 0};
  adapter.lowLevel.send = (channel, payload) => sent.push(payload);
  const controller = new AbortController();
  const pending = fetchInternet(spec.host.summary + '?scope=account&range=all&singer=profile-a', {method: 'GET', signal: controller.signal});
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(state.pending.size, 1);
  assert.match([...state.pending.values()][0].listContext, /profile-a/);
  controller.abort();
  assert.equal(state.pending.size, 0, 'the account filter leaves memory immediately');
  const reply = await pending.catch(error => error);
  assert.ok(reply?.name === 'AbortError' || reply?.status >= 400, String(reply));
  const id = sent.map(m => m?.envelope?.id).find(Boolean);
  assert.ok(id);
  adapter.handle({type: 'response', request_id: id, accepted: true, data: {schema: 2, scope: 'account'}});
  assert.equal(state.pending.size, 0, 'a late frame is ignored');
});
