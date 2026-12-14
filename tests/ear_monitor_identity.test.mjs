import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const remote = readFileSync(new URL('../static/remote.js', import.meta.url), 'utf8');
const engine = readFileSync(new URL('../static/remote-ear-monitor.js', import.meta.url), 'utf8');
const createClient = remote.slice(remote.indexOf('function createClientId()'), remote.indexOf('function clientHeaders('));
const ui = remote.slice(remote.indexOf('const remoteEarMonitorRoot ='), remote.indexOf('function renderRemoteEarMonitor()'));
const prefix = 'bilikara.ear-monitor.v1.';
const identityKey = 'bilikara.remote.ear-monitor-device.v1';

class Storage {
  constructor(entries = []) { this.values = new Map(entries); this.scans = 0; this.removed = []; this.reads = 0; this.writes = 0; }
  get length() { return this.values.size; }
  key(index) { this.scans++; return [...this.values.keys()][index] ?? null; }
  getItem(key) { this.reads++; return this.values.get(key) ?? null; }
  setItem(key, value) { this.writes++; this.values.set(key, String(value)); }
  removeItem(key) { this.removed.push(key); this.values.delete(key); }
}

function page(storage, name, mode = 'local', capable = true) {
  const document = Object.assign(new EventTarget(), {hidden: false});
  const root = {ownerDocument: document};
  document.getElementById = () => root;
  const snapshot = {
    state_epoch: 'host', state_revision: 1, playback_generation: 2,
    capabilities: {ear_monitor: capable}, player_settings: {ear_monitor_enabled: true, key_shift: 0},
    current_item: {id: 'song', artifact_set_id: 'artifact', cache_status: 'ready'}, playlist: [],
    player_status: {item_id: 'song', playback_generation: 2, observed_phase: 'paused',
      anchor: {host_mono_ms: 1000, audio_time: 20, rate: 1, paused: true, play_intent: false, source: 'web'}},
  };
  const audio = Object.assign(new EventTarget(), {
    paused: true, readyState: 4, currentTime: 0, duration: 120, playbackRate: 1, plays: 0,
    canPlayType: () => 'probably', load() {},
    play() { this.plays++; this.paused = false; return Promise.resolve(); }, pause() { this.paused = true; },
    removeAttribute(name) { if (name === 'src') this.src = ''; },
  });
  const clock = {now: () => 1000, setTimeout: () => 1, clearTimeout() {}, sleep: async () => {}};
  const calls = [];
  const fetch = async url => {
    calls.push(url);
    const data = url.includes('/clock') ? {host_mono_ms: 1000} : {items: [{
      item_id: 'song', artifact_set_id: 'artifact', role: 'current', host_selected_variant_id: 'p1',
      tracks: ['p1', 'p2'].map(id => ({id, label: id, state: 'ready', delivery: 'original', mime: 'audio/mp4',
        url: `/api/ear-monitor/audio/song/artifact/${id}`})),
    }]};
    return {ok: true, status: 200, json: async () => ({ok: true, data})};
  };
  let serial = 0, mounted;
  const context = vm.createContext({URL, URLSearchParams, AbortController, Blob, document, localStorage: storage, fetch,
    crypto: {randomUUID: () => `${name}-uuid-${++serial}`}, performance: {now: clock.now},
    setTimeout: clock.setTimeout, clearTimeout: clock.clearTimeout,
    state: {data: snapshot, remoteConnectionPhase: 'connected'}, BilikaraRemoteTransport: {mode},
    t: key => key, renderRemoteEarMonitor() {}, bindRemoteEarMonitor() {},
  });
  context.window = context;
  vm.runInContext(engine, context);
  const mount = context.BilikaraEarMonitor.mount;
  context.BilikaraEarMonitor = {mount(root, ctx) { mounted = ctx; return mount(root, {...ctx, audio, clock, fetch}); }};
  vm.runInContext(createClient + '\nstate.clientId = createClientId();\n' + ui
    + '\nglobalThis.identityUi = {syncRemoteEarMonitor, get controller() {return remoteEarMonitorController;}, remoteEarMonitorDeviceId};', context);
  context.identityUi.syncRemoteEarMonitor(snapshot);
  return {context, root, audio, calls, snapshot, controller: context.identityUi.controller,
    deviceId: mounted?.deviceId, clientId: context.state.clientId, refresh: () => context.identityUi.syncRemoteEarMonitor(snapshot)};
}

test('LAN ear-monitor identity survives fresh page state and real engine restores enabled, lead and selected track', async t => {
  const storage = new Storage();
  const first = page(storage, 'first');
  t.after(() => first.controller.destroy());
  await first.controller.setEnabled(true);
  first.controller.setLeadMs(370);
  first.controller.selectTrack('p2');
  for (let i = 0; i < 24; i++) await Promise.resolve();
  const key = prefix + encodeURIComponent(first.deviceId);
  assert.deepEqual(JSON.parse(storage.getItem(key)), {enabled: true, leadMs: 370, selectedTrackId: 'p2'});
  first.controller.destroy();

  const second = page(storage, 'second');
  t.after(() => second.controller.destroy());
  assert.notEqual(second.clientId, first.clientId, 'transport endpoints remain document scoped');
  assert.equal(second.deviceId, first.deviceId, 'UI supplies a durable preference identity to R1');
  assert.notEqual(second.deviceId, second.clientId);
  assert.equal(second.controller.getState().enabled, true);
  assert.equal(second.controller.getState().leadMs, 370);
  assert.equal(second.controller.getState().status, 'resume_required');
  assert.equal(second.audio.plays, 0, 'refresh cannot bypass the new-document audio gesture');
  await second.controller.resume();
  assert.equal(second.controller.getState().selectedTrackId, 'p2');
  assert(second.calls.some(url => url.includes('want=p2')));
  const writes = storage.writes;
  second.refresh();
  assert.equal(storage.writes, writes, 'ordinary snapshots do not repeatedly initialize or clean storage');
  assert.equal([...storage.values.keys()].filter(key => key.startsWith(prefix)).length, 1);
});

test('mount migrates a sole valid legacy preference, removes only orphan keys, and never overwrites current preferences', t => {
  const saved = JSON.stringify({enabled: true, leadMs: 210, selectedTrackId: 'p2'});
  const other = [['bilikara.ui.language', 'ja'], ['bilikara.internetRemote.identity.v1', 'user'],
    ['bilikara.ear-monitor.v10.other', 'different-prefix'], ['other-key', 'untouched']];
  const storage = new Storage([...other, [prefix + 'old-page-uuid', saved], [prefix + 'broken', '{']]);
  const first = page(storage, 'migration');
  t.after(() => first.controller.destroy());
  const key = prefix + first.deviceId;
  assert.equal(storage.getItem(key), saved);
  assert.equal(first.controller.getState().status, 'resume_required');
  assert.equal(storage.getItem(prefix + 'old-page-uuid'), null);
  assert.equal(storage.getItem(prefix + 'broken'), null);
  for (const [key, value] of other) assert.equal(storage.getItem(key), value);
  assert(storage.removed.every(old => old.startsWith(prefix) && old !== key));
  storage.setItem(prefix + 'later-orphan', JSON.stringify({enabled: false, leadMs: 900, selectedTrackId: 'p1'}));
  const second = page(storage, 'keep-current');
  t.after(() => second.controller.destroy());
  assert.equal(second.deviceId, first.deviceId);
  assert.equal(storage.getItem(key), saved);
  assert.equal(storage.getItem(prefix + 'later-orphan'), null);
});

test('cleanup has fixed scan/delete budgets and retains progress across page loads', t => {
  const storage = new Storage(Array.from({length: 180}, (_, i) => [prefix + `orphan-${i}`, '{}']));
  storage.setItem('unrelated', 'keep');
  const first = page(storage, 'bounded-1');
  t.after(() => first.controller.destroy());
  assert.equal(storage.scans, 128);
  assert.equal(storage.removed.length, 32);
  assert(storage.removed.every(key => key.startsWith(prefix)));
  assert.equal(storage.getItem('unrelated'), 'keep');
  assert.equal(JSON.parse(storage.getItem(identityKey)).id, first.deviceId);
  const cursor = JSON.parse(storage.getItem(identityKey)).cursor;
  assert(cursor >= 0);
  const second = page(storage, 'bounded-2');
  t.after(() => second.controller.destroy());
  assert.equal(second.deviceId, first.deviceId);
  assert(storage.scans <= 256);
  assert(storage.removed.length <= 64);
  assert.notEqual(JSON.parse(storage.getItem(identityKey)).cursor, cursor);
});

test('public Remote and absent LAN capability never mount or inspect local ear-monitor storage', () => {
  for (const [mode, capable] of [['internet', true], ['local', false]]) {
    const storage = new Storage([[prefix + 'orphan', 'keep']]);
    const result = page(storage, mode, mode, capable);
    assert.equal(result.controller, null);
    assert.equal(result.root.hidden, true);
    assert.equal(storage.reads, 0);
    assert.equal(storage.writes, 0);
    assert.deepEqual(storage.removed, []);
  }
});

test('storage write denial keeps legacy preferences and allows a document-local monitor', t => {
  const storage = new Storage([[prefix + 'legacy', '{"enabled":true,"leadMs":100,"selectedTrackId":"p1"}']]);
  storage.setItem = () => { throw new Error('quota or storage denied'); };
  const result = page(storage, 'denied');
  t.after(() => result.controller.destroy());
  assert(result.controller);
  assert.deepEqual(storage.removed, []);
  assert(storage.getItem(prefix + 'legacy'));
  assert.equal(result.context.identityUi.remoteEarMonitorDeviceId(), result.deviceId);
});
