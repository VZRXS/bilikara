import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../static/remote-ear-monitor.js', import.meta.url), 'utf8');
const scope = {};
vm.runInNewContext(source, scope);
const { ClockEstimator, clockSample, projectAnchor, correctionFor, preferences } = scope.BilikaraEarMonitor;

function snapshot({ at = 1000, position = 10, paused = false, intent = true, source = 'web', generation = 1 } = {}) {
  return {
    state_epoch: 'host-a', state_revision: 1, playback_generation: generation,
    capabilities: { ear_monitor: true }, current_item: { id: 'song', artifact_set_id: 'a', cache_status: 'ready' },
    playlist: [], player_settings: { av_delay: { effective_delay_ms: 250 }, key_shift: 0 },
    player_status: { item_id: 'song', playback_generation: generation, status_sequence: 1,
      anchor: { host_mono_ms: at, audio_time: position, media_time: position + .25,
        av_delay_ms: 250, rate: 1, paused, play_intent: intent, source } },
  };
}

test('clock synchronization chooses minimum RTT and rejects malformed samples', () => {
  const clock = new ClockEstimator();
  assert.equal(clock.hostNow(20), null);
  assert.equal(clock.synchronize([]), false);
  assert.equal(clockSample(10, 9, 11), null);
  for (const invalid of [NaN, Infinity, null, '1']) assert.equal(clockSample(1, 3, invalid), null);
  clock.synchronize([clockSample(0, 30, 20), clockSample(100, 102, 151), clockSample(200, 210, 257)]);
  assert.equal(clock.rtt, 2);
  assert.equal(clock.hostNow(1000), 1050);
});

test('sliding heartbeat floor keeps either 50 ppm clock drift below 20 ms for three hours', () => {
  for (const ppm of [-50, 50]) {
    const clock = new ClockEstimator();
    const local = host => 137 + host * (1 + ppm / 1e6);
    const synchronize = at => clock.synchronize(Array.from({ length: 8 }, (_, i) => {
      const rtt = i === 3 ? 2 : 4 + i * 2;
      return clockSample(local(at - rtt / 2), local(at + rtt / 2), at);
    }));
    synchronize(0);
    let maximum = 0, rounds = 1;
    for (let host = 1000; host <= 3 * 60 * 60 * 1000; host += 1000) {
      const arrival = host + 1 + (host / 1000 % 7);
      if (clock.heartbeat(host, local(arrival))) { synchronize(arrival); rounds++; }
      maximum = Math.max(maximum, Math.abs(clock.hostNow(local(arrival)) - arrival));
    }
    assert.ok(maximum < 20, `${ppm} ppm: ${maximum} ms`);
    assert.ok(rounds > 20, 'drift is actually measured and resynchronized');
  }
});

test('random 50–400 ms startup delays are removed without changing the user lead', () => {
  let seed = 12345;
  for (let i = 0; i < 200; i++) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const delay = 50 + seed % 351;
    for (const leadMs of [-250, 200, 450]) {
      const data = snapshot();
      let actual = projectAnchor(data, 1000, { leadMs }).position;
      const target = projectAnchor(data, 1000 + delay, { leadMs }).position;
      const correction = correctionFor(actual, target, { starting: true });
      assert.equal(correction.action, 'seek');
      actual = correction.time;
      assert.ok(Math.abs(actual - (10 + delay / 1000) - leadMs / 1000) < 1e-10);
    }
  }
});

test('anchor projection handles pause, resume intent, seek, AV changes and output ownership', () => {
  const data = snapshot();
  assert.equal(projectAnchor(data, 2000).position, 11.2);
  data.player_status.anchor.paused = true;
  data.player_status.anchor.play_intent = false;
  assert.equal(projectAnchor(data, 2000).position, 10.2);
  assert.equal(projectAnchor(data, 2000).playing, false);
  data.player_status.anchor.play_intent = true;
  assert.equal(projectAnchor(data, 2000).playing, true);
  assert.equal(projectAnchor(data, 5000).position, 13.2);
  assert.equal(projectAnchor(data, 5000).playing, false);
  // Repeated paused+intent observations must not extend the U1 three-second cap.
  data.player_status.anchor.host_mono_ms = 3500;
  assert.equal(projectAnchor(data, 5000, { intentStartedHostMs: 1000 }).playing, false);
  assert.equal(projectAnchor(data, 5000, { intentStartedHostMs: 1000 }).position, 10.7);
  data.player_status.anchor = { ...data.player_status.anchor, paused: false, audio_time: 100, host_mono_ms: 5000 };
  assert.equal(projectAnchor(data, 5500).position, 100.7);
  data.player_settings.av_delay.effective_delay_ms = 750;
  assert.equal(projectAnchor(data, 5500).position, 100.2);
  data.player_settings.av_delay.effective_delay_ms = -250;
  assert.equal(projectAnchor(data, 5500).position, 101.2);
  for (const source of ['cast', 'native_output', 'unknown']) {
    data.player_status.anchor.source = source;
    assert.equal(projectAnchor(data, 5500).status, 'output_unavailable');
  }
});

test('stale item/generation, missing anchors and invalid numbers cannot drive playback', () => {
  const data = snapshot();
  for (const mutate of [
    s => { s.player_status.item_id = 'old'; },
    s => { s.playback_generation++; },
    s => { s.current_item = null; },
    s => { s.player_status = null; },
    s => { s.player_status.anchor.audio_time = NaN; },
    s => { s.player_status.anchor.rate = 0; },
    s => { s.player_status.anchor.paused = 'false'; },
  ]) {
    const changed = structuredClone(data); mutate(changed);
    assert.equal(projectAnchor(changed, 2000), null);
  }
});

test('steady correction preserves pitch rate bounds and avoids seeks for matching heartbeats', () => {
  assert.equal(correctionFor(10.01, 10).action, 'none');
  assert.equal(correctionFor(10.05, 10).action, 'rate');
  assert.ok(correctionFor(10.05, 10).playbackRate < 1);
  assert.ok(correctionFor(9.95, 10).playbackRate > 1);
  for (let error = -.08; error <= .08; error += .001) {
    const correction = correctionFor(10 + error, 10);
    assert.ok(correction.playbackRate >= .98 && correction.playbackRate <= 1.02);
  }
  assert.equal(correctionFor(10.081, 10).action, 'seek');
  assert.equal(correctionFor(9.919, 10).action, 'seek');
  assert.equal(correctionFor(NaN, 10), null);
});

test('preferences default to 200 ms and clamp the shared UI range', () => {
  assert.equal(preferences().leadMs, 200);
  assert.equal(preferences({ leadMs: '250' }).leadMs, 200);
  assert.equal(preferences({ leadMs: 10000 }).leadMs, 5000);
  assert.equal(preferences({ leadMs: -10000 }).leadMs, -5000);
  assert.equal(preferences({ leadMs: 250.4 }).leadMs, 250);
});

async function flush() { for (let i = 0; i < 100; i++) await Promise.resolve(); }

class SimulatedTime {
  at = 1000;
  sequence = 0;
  timers = new Map();
  now = () => this.at;
  setTimeout = (callback, ms) => { const id = ++this.sequence; this.timers.set(id, { at: this.at + ms, callback }); return id; };
  clearTimeout = id => this.timers.delete(id);
  async advance(ms) {
    await flush();
    const until = this.at + ms;
    for (;;) {
      const next = [...this.timers].filter(([, timer]) => timer.at <= until).sort((a, b) => a[1].at - b[1].at)[0];
      if (!next) break;
      this.at = next[1].at; this.timers.delete(next[0]); next[1].callback(); await flush();
    }
    this.at = until; await flush();
  }
}

class SimulatedAudio extends EventTarget {
  constructor(clock, delay) {
    super(); this.clock = clock; this.delay = delay; this.paused = true; this.duration = 180;
    this.readyState = 0; this.seeking = false; this.ended = false; this.plays = []; this.seeks = [];
    this._time = 0; this._at = clock.now(); this._rate = 1; this.advancing = false; this.serial = 0;
  }
  set src(value) { this._src = value; this._time = 0; this._at = this.clock.now(); this.readyState = 1; }
  get src() { return this._src; }
  get currentTime() { return this._time + (this.advancing ? (this.clock.now() - this._at) * this._rate / 1000 : 0); }
  set currentTime(value) { this._time = value; this._at = this.clock.now(); this.seeks.push(value); }
  get playbackRate() { return this._rate; }
  set playbackRate(value) { this._time = this.currentTime; this._at = this.clock.now(); this._rate = value; }
  canPlayType(type) { return type.includes('ec-3') ? '' : 'probably'; }
  play() {
    this.plays.push({ at: this.clock.now(), src: this.src });
    if (this.blocked) return Promise.reject(Object.assign(new Error('gesture required'), { name: 'NotAllowedError' }));
    this.paused = false;
    if (this.src?.startsWith('data:')) return Promise.resolve();
    const serial = ++this.serial;
    return new Promise((resolve, reject) => this.clock.setTimeout(() => {
      if (serial !== this.serial || this.paused) { reject(Object.assign(new Error('stale play'), { name: 'AbortError' })); return; }
      this._at = this.clock.now(); this.advancing = true; this.dispatchEvent(new Event('playing')); resolve();
    }, this.delay));
  }
  pause() {
    const wasPaused = this.paused;
    this._time = this.currentTime; this._at = this.clock.now(); this.advancing = false; this.paused = true; this.serial++;
    if (!wasPaused) this.dispatchEvent(new Event('pause'));
  }
  removeAttribute(name) { if (name === 'src') { this._src = ''; this.readyState = 0; } }
  load() { if (this.src && !this.src.startsWith('data:')) queueMicrotask(() => this.dispatchEvent(new Event('loadedmetadata'))); }
}

function fixture({ delay = 200, transportMode = 'local', storage = new Map(), deviceId = 'phone-a', initial = snapshot() } = {}) {
  const clock = new SimulatedTime(), audio = new SimulatedAudio(clock, delay);
  const document = Object.assign(new EventTarget(), { hidden: false });
  const root = { ownerDocument: document };
  const calls = [], models = [];
  let current = initial, eventSource = new EventTarget(), catalog;
  const store = { getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value) };
  const context = { URL, URLSearchParams, AbortController };
  vm.runInNewContext(source, context);
  const tracksFor = item => ({ item_id: item.id, artifact_set_id: item.artifact_set_id, role: 'current', host_selected_variant_id: 'p1', tracks: [
    { id: 'p1', label: 'Original', state: 'ready', delivery: 'original', mime: 'audio/mp4', codec: 'mp4a.40.2', url: `/api/ear-monitor/audio/${item.id}/${item.artifact_set_id}/p1` },
    { id: 'p2', label: 'Instrumental', state: 'ready', delivery: 'original', mime: 'audio/mp4', codec: 'mp4a.40.2', url: `/api/ear-monitor/audio/${item.id}/${item.artifact_set_id}/p2` },
  ] });
  const fetch = async (url, options) => {
    calls.push({ url, options, at: clock.now() });
    const data = url.includes('/clock') ? { host_mono_ms: clock.now() }
      : catalog || { items: current.current_item ? [tracksFor(current.current_item)] : [] };
    return { ok: true, status: 200, json: async () => ({ ok: true, data }) };
  };
  const ctx = { clock, audio, fetch, storage: store, getSnapshot: () => current, getEventSource: () => eventSource,
    onChange: model => models.push(model), t: value => value, deviceId, transportMode };
  const controller = context.BilikaraEarMonitor.mount(root, ctx);
  return { controller, clock, audio, calls, models, storage, root, ctx,
    mount: () => context.BilikaraEarMonitor.mount(root, ctx),
    setSnapshot(data) { current = data; controller.update(data); }, snapshot: () => current,
    setCatalog(data) { catalog = data; }, tracksFor,
    get eventSource() { return eventSource; }, set eventSource(value) { eventSource = value; },
    async start() { const pending = controller.setEnabled(true); await flush(); await pending; await clock.advance(delay); },
    expected: () => projectAnchor(current, clock.now(), { leadMs: controller.getState().leadMs }).position,
  };
}

test('mount is idempotent and activation unlocks synchronously before clock/catalog I/O', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  assert.equal(f.mount(), f.controller);
  const pending = f.controller.setEnabled(true);
  assert.equal(f.audio.plays.length, 1);
  assert.ok(f.audio.plays[0].src.startsWith('data:audio/wav;'));
  assert.equal(f.calls.length, 0, 'network is deferred until after gesture unlock');
  assert.equal(f.controller.setEnabled(true), pending, 'pending activation is shared');
  await flush(); await pending; await f.clock.advance(200);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 8);
  assert.equal(f.calls.filter(call => call.url.includes('/tracks')).length, 1);
  assert.equal(f.audio.preservesPitch, true);
  assert.equal(f.audio.muted, false);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-9);
  const seeks = f.audio.seeks.length;
  await f.clock.advance(5000);
  assert.equal(f.audio.seeks.length, seeks, 'matching local projections never periodically seek');
});

test('actual playing events cancel 50–400 ms startup latency at the fixed 200 ms user lead', async t => {
  for (const delay of [50, 73, 117, 200, 283, 351, 400]) {
    const f = fixture({ delay }); t.after(() => f.controller.destroy());
    await f.start();
    assert.equal(f.controller.getState().leadMs, 200);
    assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-8, `${delay} ms startup`);
  }
});

test('pause/resume, seek, AV delay, output changes and generation changes retain the same audio', async t => {
  const f = fixture({ delay: 100 }); t.after(() => f.controller.destroy()); await f.start();
  let data = structuredClone(f.snapshot());
  data.state_revision++;
  data.player_status.anchor = { ...data.player_status.anchor, host_mono_ms: f.clock.now(), audio_time: 10.1, paused: true, play_intent: false };
  f.setSnapshot(data);
  assert.equal(f.audio.paused, true);
  assert.ok(Math.abs(f.audio.currentTime - 10.3) < 1e-8);
  await f.clock.advance(1000);
  data = structuredClone(data); data.state_revision++; data.player_status.anchor.host_mono_ms = f.clock.now();
  data.player_status.anchor.play_intent = true; f.setSnapshot(data); await f.clock.advance(100);
  assert.equal(f.audio.paused, false);
  assert.equal(f.controller.getState().status, 'aligning');
  data = structuredClone(data); data.state_revision++; data.player_status.anchor.paused = false;
  data.player_status.anchor.audio_time = 70; data.player_status.anchor.host_mono_ms = f.clock.now(); f.setSnapshot(data);
  assert.ok(Math.abs(f.audio.currentTime - 70.2) < 1e-8);
  data = structuredClone(data); data.state_revision++; data.player_settings.av_delay.effective_delay_ms = 750; f.setSnapshot(data);
  assert.ok(Math.abs(f.audio.currentTime - 69.7) < 1e-8);
  data = structuredClone(data); data.state_revision++; data.player_status.anchor.source = 'cast'; f.setSnapshot(data);
  assert.equal(f.audio.paused, true); assert.equal(f.controller.getState().status, 'output_unavailable');
  data = snapshot({ at: f.clock.now(), position: 1, generation: 2 });
  data.state_revision = f.snapshot().state_revision + 1;
  data.current_item = { ...data.current_item, id: 'next', artifact_set_id: 'b' }; data.player_status.item_id = 'next';
  f.setSnapshot(data); await flush(); await f.clock.advance(100);
  assert.equal(f.audio.src, '/api/ear-monitor/audio/next/b/p1');
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .031);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.audio.plays.filter(play => play.src.startsWith('data:')).length, 1, 'no new unlock across songs');
});

test('interruption requires resume and resume calls play before returning its Promise', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.audio.pause();
  assert.equal(f.controller.getState().status, 'resume_required');
  const before = f.audio.plays.length;
  const pending = f.controller.resume();
  assert.equal(f.audio.plays.length, before + 1);
  await f.clock.advance(200); await pending; await f.clock.advance(200);
  assert.notEqual(f.controller.getState().status, 'resume_required');
  f.audio.blocked = true; f.audio.pause(); await f.controller.resume();
  assert.equal(f.controller.getState().status, 'resume_required');
});

test('unsupported and failed audio switches to another track without affecting Host state', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  const item = f.tracksFor(f.snapshot().current_item); item.tracks[0].codec = 'ec-3';
  f.setCatalog({ items: [item] }); await f.start();
  assert.equal(f.controller.getState().selectedTrackId, 'p2');
  f.audio.error = { code: 3 }; f.audio.dispatchEvent(new Event('error')); await flush();
  assert.equal(f.controller.getState().status, 'no_tracks');
  assert.ok(f.calls.every(call => !call.options.method || call.options.method === 'GET'), 'never sends a Host playback command');
});

test('device preferences persist independently and restored enable requires a gesture', async t => {
  const storage = new Map(), f = fixture({ storage }); await f.start();
  f.controller.setLeadMs(7000); f.controller.selectTrack('p2'); f.controller.destroy();
  const restored = fixture({ storage }); t.after(() => restored.controller.destroy());
  assert.equal(restored.controller.getState().leadMs, 5000);
  assert.equal(restored.controller.getState().status, 'resume_required');
  assert.equal(restored.audio.plays.length, 0); assert.equal(restored.calls.length, 0);
  const other = fixture({ storage, deviceId: 'phone-b' }); t.after(() => other.controller.destroy());
  assert.equal(other.controller.getState().leadMs, 200); assert.equal(other.controller.getState().enabled, false);
  await restored.start();
  assert.equal(restored.controller.getState().selectedTrackId, 'p2');
});

test('internet and absent capability never unlock or fetch ear monitor endpoints', async t => {
  for (const options of [{ transportMode: 'internet' }, { initial: { ...snapshot(), capabilities: {} } }]) {
    const f = fixture(options); t.after(() => f.controller.destroy()); await f.controller.setEnabled(true);
    assert.equal(f.audio.plays.length, 0); assert.equal(f.calls.length, 0);
    assert.equal(f.controller.getState().status, 'unavailable');
  }
});

test('SSE reconnect removes old heartbeat/error listeners and resynchronizes on the new connection', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const old = f.eventSource; f.eventSource = new EventTarget(); f.controller.update(f.snapshot());
  old.dispatchEvent(new Event('error'));
  assert.notEqual(f.controller.getState().status, 'disconnected');
  f.eventSource.dispatchEvent(new Event('error'));
  assert.equal(f.controller.getState().status, 'disconnected'); assert.equal(f.audio.paused, true);
  f.controller.setConnected(true); await flush(); await f.clock.advance(200);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 16);
  assert.equal(f.controller.getState().status, 'aligned');
});

test('tentative playback stops at exactly three seconds and repeated anchors cannot extend the deadline', async t => {
  const f = fixture({ initial: snapshot({ paused: true, intent: true }) }); t.after(() => f.controller.destroy()); await f.start();
  await f.clock.advance(1300);
  const repeated = structuredClone(f.snapshot()); repeated.state_revision++;
  repeated.player_status.anchor.host_mono_ms = f.clock.now(); f.setSnapshot(repeated);
  await f.clock.advance(1499);
  assert.equal(f.audio.paused, false);
  await f.clock.advance(1);
  assert.equal(f.clock.now(), 4000);
  assert.equal(f.audio.paused, true);
  const held = f.audio.currentTime;
  await f.clock.advance(10000);
  assert.equal(f.audio.currentTime, held, 'the expired hold never jumps back to repeated frozen video observations');
  assert.equal(f.controller.getState().status, 'aligning');
});

test('disable during activation ignores late clock/catalog results and releases timers', async () => {
  const f = fixture();
  const pending = f.controller.setEnabled(true); await f.controller.setEnabled(false); await pending; await flush();
  assert.equal(f.controller.getState().status, 'off');
  assert.equal(f.audio.paused, true); assert.equal(f.audio.src, '');
  assert.equal(f.calls.length, 0);
  f.controller.destroy(); assert.equal(f.clock.timers.size, 0);
});

test('capability removal stops audio and prevents requests until capability returns', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const data = structuredClone(f.snapshot()); data.state_revision++; data.capabilities.ear_monitor = false; f.setSnapshot(data);
  assert.equal(f.controller.getState().status, 'unavailable'); assert.equal(f.audio.paused, true);
  const requests = f.calls.length; await f.clock.advance(5000); assert.equal(f.calls.length, requests);
  const restored = structuredClone(data); restored.state_revision++; restored.capabilities.ear_monitor = true;
  f.setSnapshot(restored); await flush(); await f.clock.advance(200);
  assert.equal(f.controller.getState().status, 'aligned');
});
