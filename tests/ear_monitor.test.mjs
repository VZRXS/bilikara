import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const source = readFileSync(new URL('../static/remote-ear-monitor.js', import.meta.url), 'utf8');
const scope = {};
vm.runInNewContext(source, scope);
const { ClockEstimator, clockSample, qualifiedClockSamples, projectAnchor, correctionFor, alignmentEvent, preferences, limits, seekResumeDelay, smoothSeekDelay } = scope.BilikaraEarMonitor;

function snapshot({ at = 1000, position = 10, paused = false, intent = true, source = 'web', generation = 1, phase = paused ? 'paused' : 'playing' } = {}) {
  return {
    state_epoch: 'host-a', state_revision: 1, playback_generation: generation,
    capabilities: { ear_monitor: true }, current_item: { id: 'song', artifact_set_id: 'a', cache_status: 'ready' },
    playlist: [], player_settings: { av_delay: { effective_delay_ms: 250 }, key_shift: 0 },
    player_status: { item_id: 'song', playback_generation: generation, status_sequence: 1, observed_phase: phase,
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

test('clock quality needs three finite probes within the 30ms RTT gate', () => {
  const good = [clockSample(0, 2, 1), clockSample(100, 130, 115), clockSample(200, 204, 202)];
  assert.equal(qualifiedClockSamples(good.slice(0, 2)).length, 0);
  assert.equal(qualifiedClockSamples([...good, null, clockSample(0, 31, 15), { offset: NaN, rtt: 1, at: 1 }]).length, 3);
});

// D3 is an intentional user-requested change: calibration is event driven.
// These former drift-chasing tests now prohibit heartbeat recalibration.
test('either 50 ppm clock drift leaves event calibration unchanged for three hours', () => {
  for (const ppm of [-50, 50]) {
    const clock = new ClockEstimator();
    const local = host => 137 + host * (1 + ppm / 1e6);
    const synchronize = at => clock.synchronize(Array.from({ length: 8 }, (_, i) => {
      const rtt = i === 3 ? 2 : 4 + i * 2;
      return clockSample(local(at - rtt / 2), local(at + rtt / 2), at);
    }));
    synchronize(0);
    const offset = clock.offset;
    let maximum = 0, rounds = 1;
    for (let host = 1000; host <= 3 * 60 * 60 * 1000; host += 1000) {
      const arrival = host + 1 + (host / 1000 % 7);
      if (clock.heartbeat(host, local(arrival))) { synchronize(arrival); rounds++; }
      maximum = Math.max(maximum, Math.abs(clock.hostNow(local(arrival)) - arrival));
    }
    assert.ok(maximum > 500, 'the test exercises real drift rather than a matching clock');
    assert.equal(clock.offset, offset);
    assert.equal(rounds, 1, 'heartbeats never request another calibration');
  }
});

test('delayed first heartbeats do not repeatedly resynchronize an otherwise stable clock', () => {
  const clock = new ClockEstimator();
  for (let round = 0; round < 8; round++) {
    const base = round * 100000;
    clock.synchronize([clockSample(base, base + 2, base + 1)]);
    for (let sample = 0; sample < 60; sample++) {
      const host = base + (sample + 1) * 1000;
      const delay = [80, 30, 5, 1][sample] ?? 1 + sample % 7;
      assert.equal(clock.heartbeat(host, host + delay), false, `round ${round}, sample ${sample}`);
    }
  }
});

test('even sustained heartbeat floor changes never request playback resynchronization', () => {
  for (const direction of [-1, 1]) {
    const clock = new ClockEstimator(); clock.synchronize([clockSample(0, 2, 1)]);
    for (let i = 1; i <= 4; i++) assert.equal(clock.heartbeat(i * 1000, i * 1000 + 2), false);
    // Long gaps and sustained changes used to trigger drift recalibration.
    for (let i = 0; i < 3; i++) {
      const host = 40000 + i * 1000;
      assert.equal(clock.heartbeat(host, host + 2 + direction * 20), false);
    }
  }
  const clock = new ClockEstimator(); clock.synchronize([clockSample(0, 2, 1)]);
  for (let i = 1; i <= 4; i++) clock.heartbeat(i * 1000, i * 1000 + 2);
  assert.equal(clock.heartbeat(40000, 40030), false, 'one high-floor observation is insufficient');
  assert.equal(clock.heartbeat(41000, 41002), false, 'returning in band cancels the pending change');
  assert.equal(clock.heartbeat(80000, 80030), false);
  assert.equal(clock.heartbeat(81000, 81030), false);
  assert.equal(clock.heartbeat(82000, 82030), false, 'D3 ignores drift as well as jitter');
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

test('steady playback stays at rate one and only a >=500ms discontinuity permits a fallback seek', () => {
  assert.equal(correctionFor(10.01, 10).action, 'none');
  for (let error = -.499; error <= .499; error += .001) {
    const correction = correctionFor(10 + error, 10);
    assert.equal(correction.action, 'none');
    assert.equal(correction.playbackRate, 1);
  }
  assert.equal(correctionFor(10.5, 10).action, 'seek');
  assert.equal(correctionFor(9.5, 10).action, 'seek');
  assert.equal(correctionFor(10.001, 10, { force: true }).action, 'seek', 'manual/event alignment also applies small changes');
  assert.equal(correctionFor(NaN, 10), null);
});

test('preferences default to 200 ms and clamp the shared UI range', () => {
  assert.equal(preferences().leadMs, 200);
  assert.equal(preferences({ leadMs: '250' }).leadMs, 200);
  assert.equal(preferences({ leadMs: 10000 }).leadMs, 5000);
  assert.equal(preferences({ leadMs: -10000 }).leadMs, -5000);
  assert.equal(preferences({ leadMs: 250.4 }).leadMs, 250);
});

test('seek latency removes elapsed media progress and smooths the session estimate', () => {
  assert.ok(Math.abs(seekResumeDelay(1000, 1240, 10, 10.04) - 200) < 1e-8);
  assert.equal(seekResumeDelay(1000, 1200, 10, 10, false), 200);
  assert.ok(Math.abs(seekResumeDelay(1000, 1500, 10, 10.529) + 29) < 1e-8, 'stable media-clock advance is signed compensation');
  assert.equal(seekResumeDelay(1000, 1100, 10, 11), null, 'an ignored seek is not a negative decoder delay');
  assert.equal(smoothSeekDelay(null, 200), 200);
  assert.equal(smoothSeekDelay(200, 300), 225);
  assert.equal(smoothSeekDelay(200, null), 200);
});

test('W1 captured post-seek blocks have a different clock intercept from the seeked callback', () => {
  // Anonymized relative wall/media milliseconds from d3-initial-seek0/200:
  // callback timing was accurate, but the first rendered blocks advanced the
  // media clock. These observations cannot be represented by wall seek time.
  for (const { landedMs, samples } of [
    { landedMs: .5, samples: [[268.5, 297.333, -28.833], [528.6, 553.333, -24.733], [798.9, 809.333, -10.433]] },
    { landedMs: 202.2, samples: [[463.2, 276, 187.2], [731.7, 532, 199.7], [1001.7, 809.333, 192.367]] },
  ]) for (const [wallMs, mediaMs, expected] of samples) {
    const intercept = seekResumeDelay(0, wallMs, 0, mediaMs / 1000);
    assert.ok(intercept !== null && Math.abs(intercept - expected) < .001);
    assert.ok(intercept < landedMs, 'later block positions reveal the seeked-time undermeasurement');
  }
});

test('only playback events and large Host trajectory jumps request alignment [D3]', () => {
  const before = snapshot(), progress = snapshot({ at: 6000, position: 15 });
  progress.state_revision++; progress.player_status.status_sequence++;
  assert.equal(alignmentEvent(before, progress), null, 'fresh timestamps and sequences are ordinary observations');
  progress.player_status.anchor.audio_time += .1;
  assert.equal(alignmentEvent(before, progress), null, 'small observation jitter never seeks the Remote');
  progress.player_status.anchor.audio_time = 15.5;
  assert.equal(alignmentEvent(before, progress), 'host_jump');
  for (const [mutate, reason] of [
    [data => { data.playback_generation++; data.player_status.playback_generation++; }, 'program'],
    [data => { data.player_status.anchor.paused = true; data.player_status.anchor.play_intent = false; }, 'playback'],
    [data => { data.player_status.observed_phase = 'starting'; }, 'playback'],
    [data => { data.player_settings.av_delay.effective_delay_ms = 275; }, 'av_delay'],
  ]) {
    const data = structuredClone(before); mutate(data);
    assert.equal(alignmentEvent(before, data), reason);
  }
  const keyShift = structuredClone(before); keyShift.player_settings.key_shift = 2;
  assert.equal(alignmentEvent(before, keyShift), null, 'Host pitch is still not copied to Remote audio');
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
  constructor(clock, delay, seekDelay = 0) {
    super(); this.clock = clock; this.delay = delay; this.seekDelay = seekDelay; this.seekSerial = 0; this.paused = true; this.duration = 180;
    this.readyState = 0; this.seeking = false; this.ended = false; this.plays = []; this.seeks = [];
    this.unlockEvents = []; this.rateWrites = []; this.volumeWrites = []; this.volumeWritable = false;
    this._time = 0; this._at = clock.now(); this._rate = 1; this.advancing = false; this.serial = 0;
    // Browsers fire timeupdate about every 250ms while media plays (Chromium ~260ms).
    this.timeupdateMs = 250; this.ticking = false;
  }
  startTimeupdates() {
    if (this.ticking || !this.timeupdateMs) return;
    this.ticking = true;
    const tick = () => {
      if (!this.advancing || this.paused) { this.ticking = false; return; }
      if (!this.seeking) this.dispatchEvent(new Event('timeupdate'));
      this.clock.setTimeout(tick, this.timeupdateMs);
    };
    this.clock.setTimeout(tick, this.timeupdateMs);
  }
  set src(value) { this.seekSerial++; this.seeking = false; this._src = value; this._time = 0; this._at = this.clock.now(); this.readyState = 1; this.error = null; }
  get src() { return this._src; }
  get currentTime() {
    const raw = this._time + (this.advancing ? (this.clock.now() - this._at) * this._rate / 1000 : 0);
    // W1 Chromium: only exact silence (muted or volume 0) shifts the clock.
    const silent = this.muted || this.volume === 0;
    return raw + (this.advancing && this.mediaClockShape ? this.mediaClockShape(this.clock.now() - this.resumedAt, this.resumeKind) / 1000 : 0)
      - (this.advancing && silent && this.silentClockOffsetMs ? this.silentClockOffsetMs / 1000 : 0);
  }
  // Volume is read-only by default (iOS); Chromium-like cases opt in.
  get volume() { return this._volume ?? 1; }
  set volume(value) { if (this.volumeWritable) { this._volume = value; this.volumeWrites.push(value); } }
  set currentTime(value) {
    const running = this.advancing && !this.paused, serial = ++this.seekSerial;
    this._time = value; this._at = this.clock.now(); this.seeks.push(value);
    const seekDelay = this.seekDelay;
    if (running) { this.resumedAt = this.clock.now(); this.resumeKind = 'seek'; }
    if (!seekDelay) return;
    this.advancing = false; this.seeking = true;
    this.clock.setTimeout(() => {
      if (serial !== this.seekSerial) return;
      this._at = this.clock.now(); this.seeking = false; this.advancing = running && !this.paused;
      this.resumedAt = this.clock.now(); this.resumeKind = 'seek';
      this.dispatchEvent(new Event('seeked'));
      if (this.advancing) { this.dispatchEvent(new Event('playing')); this.startTimeupdates(); }
    }, seekDelay);
  }
  get playbackRate() { return this._rate; }
  set playbackRate(value) { this._time = this.currentTime; this._at = this.clock.now(); this._rate = value; this.rateWrites.push(value); }
  canPlayType(type) { return type.includes('ec-3') ? '' : 'probably'; }
  play() {
    this.plays.push({ at: this.clock.now(), src: this.src, muted: this.muted });
    if (this.blocked) return Promise.reject(Object.assign(new Error('gesture required'), { name: 'NotAllowedError' }));
    this.paused = false;
    if (this.src?.startsWith('data:')) return Promise.reject(Object.assign(new Error("media-src 'self' blob: blocks inline media"), { name: 'NotSupportedError' }));
    if (this.src?.startsWith('blob:')) {
      const serial = ++this.serial;
      this.unlockPending = true; this.unlockEvents.push('play');
      return new Promise((resolve, reject) => {
        const complete = () => {
          if (serial !== this.serial || this.paused) {
            this.unlockPending = false; this.unlockEvents.push('aborted');
            reject(Object.assign(new Error('unlock interrupted by pause'), { name: 'AbortError' }));
          } else {
            this.unlockPending = false; this.unlockEvents.push('resolved'); resolve();
          }
        };
        queueMicrotask(() => {
          if (serial !== this.serial || this.paused) { complete(); return; }
          this.unlockEvents.push('loadedmetadata');
          this.dispatchEvent(new Event('loadedmetadata'));
          queueMicrotask(complete);
        });
      });
    }
    const serial = ++this.serial;
    return new Promise((resolve, reject) => this.clock.setTimeout(() => {
      if (serial !== this.serial || this.paused) { reject(Object.assign(new Error('stale play'), { name: 'AbortError' })); return; }
      this._at = this.clock.now(); this.resumedAt = this.clock.now(); this.resumeKind = 'play';
      this.advancing = true; this.dispatchEvent(new Event('playing')); this.startTimeupdates(); resolve();
    }, this.delay));
  }
  pause() {
    if (this.unlockPending) this.unlockEvents.push('pause');
    const wasPaused = this.paused;
    this._time = this.currentTime; this._at = this.clock.now(); this.advancing = false; this.paused = true; this.serial++;
    if (!wasPaused) this.dispatchEvent(new Event('pause'));
  }
  removeAttribute(name) { if (name === 'src') { this._src = ''; this.readyState = 0; } }
  load() { if (this.src && !this.src.startsWith('blob:')) queueMicrotask(() => this.dispatchEvent(new Event('loadedmetadata'))); }
}

function fixture({ delay = 200, seekDelay = 0, pacedClock = false, transportMode = 'local', storage = new Map(), deviceId = 'phone-a', initial = snapshot(), mediaSession, playbackBridge } = {}) {
  const clock = new SimulatedTime(), audio = new SimulatedAudio(clock, delay, seekDelay);
  let frozen = false, wallShift = 0;
  const appTimers = new Map();
  const appClock = {now: clock.now, wallNow: () => clock.now() + wallShift, setTimeout(callback, ms) {
    const run = () => { appTimers.delete(id); callback(); };
    const id = clock.setTimeout(run, ms);
    appTimers.set(id, {at: clock.now() + ms, callback: run});
    if (frozen) clock.clearTimeout(id);
    return id;
  }, clearTimeout(id) { appTimers.delete(id); clock.clearTimeout(id); }};
  // Playback-only cases make network waits instantaneous. The clock-quality
  // cases opt into production pacing on the same deterministic virtual timers.
  if (!pacedClock) appClock.sleep = async () => {};
  const document = Object.assign(new EventTarget(), { hidden: false, defaultView: new EventTarget() });
  const root = { ownerDocument: document, dataset: {} };
  const calls = [], models = [];
  let current = initial, eventSource = new EventTarget(), catalog, mediaStatus = 200, responder;
  const reads = { read: 0, cancel: 0 };
  const urls = { live: new Map(), created: [], revoked: [] };
  class MediaURL extends URL {
    static createObjectURL(blob) {
      const url = `blob:http://host.test/unlock-${urls.created.length + 1}`;
      urls.created.push(url); urls.live.set(url, blob); return url;
    }
    static revokeObjectURL(url) { urls.revoked.push(url); urls.live.delete(url); }
  }
  const store = { getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value) };
  const context = { URL: MediaURL, Blob, URLSearchParams, AbortController, BilikaraRemoteEarPlayback: playbackBridge };
  vm.runInNewContext(source, context);
  const tracksFor = item => ({ item_id: item.id, artifact_set_id: item.artifact_set_id, role: 'current', host_selected_variant_id: 'p1', tracks: [
    { id: 'p1', label: 'Original', state: 'ready', delivery: 'original', mime: 'audio/mp4', codec: 'mp4a.40.2', url: `/api/ear-monitor/audio/${item.id}/${item.artifact_set_id}/p1` },
    { id: 'p2', label: 'Instrumental', state: 'ready', delivery: 'original', mime: 'audio/mp4', codec: 'mp4a.40.2', url: `/api/ear-monitor/audio/${item.id}/${item.artifact_set_id}/p2` },
  ] });
  const fetch = async (url, options) => {
    calls.push({ url, options, at: clock.now() });
    if (responder) { const result = responder(url, options); if (result) return result; }
    if (url.includes('/audio/')) return { ok: mediaStatus < 400, status: mediaStatus,
      body: { getReader: () => ({ read: async () => { reads.read++; return { done: false, value: new Uint8Array(65536) }; },
        cancel: async () => { reads.cancel++; } }) },
    };
    const data = url.includes('/clock') ? { host_mono_ms: clock.now() }
      : catalog || { items: current.current_item ? [tracksFor(current.current_item)] : [] };
    return { ok: true, status: 200, json: async () => ({ ok: true, data }) };
  };
  const ctx = { clock: appClock, audio, fetch, mediaSession, MediaMetadata: class { constructor(value) { Object.assign(this, value); } },
    storage: store, getSnapshot: () => current, getEventSource: () => eventSource,
    onChange: model => models.push(model), t: value => value, deviceId, transportMode };
  const controller = context.BilikaraEarMonitor.mount(root, ctx);
  const settle = async (ms = delay) => {
    await clock.advance(ms + 2 * seekDelay + 2 * limits.seekProbeMs);
    const deadline = clock.now() + 5000;
    while (controller.getState().diagnostics.positioningPending && clock.now() < deadline) await clock.advance(limits.seekProbeMs);
    assert.equal(controller.getState().diagnostics.positioningPending, false, 'event verification has a bounded completion');
  };
  return { controller, clock, audio, calls, models, storage, root, ctx, reads, urls,
    jumpWall(ms) { wallShift += ms; },
    freezeAppTimers(value = true) {
      frozen = value;
      for (const [id, timer] of appTimers) {
        if (frozen) clock.clearTimeout(id);
        else clock.timers.set(id, {...timer, at: Math.max(clock.now(), timer.at)});
      }
    },
    mount: () => context.BilikaraEarMonitor.mount(root, ctx),
    setSnapshot(data) { current = data; controller.update(data); }, snapshot: () => current,
    setCatalog(data) { catalog = data; }, tracksFor,
    setMediaStatus(value) { mediaStatus = value; }, setResponder(value) { responder = value; },
    get eventSource() { return eventSource; }, set eventSource(value) { eventSource = value; },
    settle,
    async start() { const pending = controller.setEnabled(true); await flush(); await pending; await settle(); },
    expected: () => projectAnchor(current, clock.now(), { leadMs: controller.getState().leadMs }).position,
  };
}

test('Android playback service follows real ear audio across screen-off and notification stop', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), { postMessage: signal => signals.push(signal) });
  const f = fixture({ playbackBridge: bridge });
  t.after(() => f.controller.destroy());
  const pending = f.controller.setEnabled(true);
  assert.ok(f.audio.plays[0].src.startsWith('blob:'));
  assert.ok(!signals.includes('playing'));
  await pending; await f.settle();
  assert.equal(signals.at(-1), 'playing');
  f.root.ownerDocument.hidden = true;
  f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
  assert.equal(signals.at(-1), 'playing');
  bridge.dispatchEvent(new MessageEvent('message', { data: 'stop' }));
  assert.equal(f.controller.getState().enabled, false);
  assert.equal(f.audio.paused, true);
  assert.equal(signals.at(-1), 'off');
});

test('Android permanent focus loss stays paused across visibility changes until explicit play', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), { postMessage: signal => signals.push(signal) });
  const f = fixture({ playbackBridge: bridge });
  t.after(() => f.controller.destroy());
  await f.start();
  assert.equal(signals.at(-1), 'playing');
  const visible = show => {
    f.root.ownerDocument.hidden = !show;
    f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
  };
  visible(false);
  f.audio.pause();
  const starts = f.audio.plays.length;
  visible(true);
  await f.clock.advance(10000);
  assert.equal(f.audio.plays.length, starts, 'permanent loss gives no gain; foreground does not request play');
  assert.equal(f.controller.getState().status, 'resume_required');
  assert.equal(signals.at(-1), 'paused');
  bridge.dispatchEvent(new MessageEvent('message', {data: 'play'}));
  await f.settle(); await f.settle();
  assert.equal(signals.at(-1), 'playing');
  assert.equal(f.audio.muted, false);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 0.1);
});

test('Android media pause keeps the monitor enabled and only explicit play resumes it', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), { postMessage: signal => signals.push(signal) });
  const f = fixture({ playbackBridge: bridge });
  t.after(() => f.controller.destroy());
  const key = data => bridge.dispatchEvent(new MessageEvent('message', { data }));
  await f.start();
  key('pause');
  assert.equal(f.controller.getState().enabled, true);
  assert.equal(signals.at(-1), 'paused');
  const stray = f.audio.play();
  await f.clock.advance(250); await stray;
  assert.equal(f.audio.paused, true);
  key('play');
  await f.settle(); await f.settle();
  assert.equal(signals.at(-1), 'playing');
  key('stop'); key('play');
  assert.equal(f.controller.getState().enabled, false);
  assert.equal(signals.at(-1), 'off');
});

function delayedClock(f, latency) {
  let count = 0;
  f.setResponder(url => {
    if (!url.includes('/clock')) return;
    const sent = f.clock.now(), { rtt, offset = 0, stamp = sent + rtt / 2 + offset } = latency(count++);
    return new Promise(resolve => f.clock.setTimeout(() => resolve({ ok: true, status: 200,
      json: async () => ({ ok: true, data: { host_mono_ms: stamp, clock_epoch: 'clock-a' } }) }), rtt));
  });
}

// CI-10d: clock sampling must never leak a rejection, call back after the
// page or engine is gone, or keep requesting after pagehide.
function trackUnhandled(t) {
  const unhandled = [];
  const onUnhandled = reason => unhandled.push(String(reason?.stack || reason));
  process.on('unhandledRejection', onUnhandled);
  t.after(() => process.off('unhandledRejection', onUnhandled));
  return unhandled;
}
const settleMicrotasks = () => new Promise(resolve => setImmediate(resolve));
const clockCalls = f => f.calls.filter(call => call.url.includes('/clock')).length;
function heldClock(f) {
  const held = { aborted: 0, sent: 0 };
  f.setResponder((url, options) => {
    if (!url.includes('/clock')) return;
    held.sent++;
    return new Promise((resolve, reject) => {
      const timer = f.clock.setTimeout(() => resolve({ ok: true, status: 200,
        json: async () => ({ ok: true, data: { host_mono_ms: f.clock.now(), clock_epoch: 'clock-a' } }) }), 400);
      options?.signal?.addEventListener('abort', () => {
        f.clock.clearTimeout(timer); held.aborted++;
        reject(Object.assign(new Error('Fetch is aborted'), { name: 'AbortError' }));
      });
    });
  });
  return held;
}

test('clock sampling failures and aborts are caught, counted and backed off (CI-10d)', async t => {
  const unhandled = trackUnhandled(t);
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  let mode = 'network';
  f.setResponder(url => {
    if (!url.includes('/clock')) return;
    if (mode === 'network') return Promise.reject(new TypeError('Load failed'));
    if (mode === 'abort') return Promise.reject(Object.assign(new Error('Fetch is aborted'), { name: 'AbortError' }));
  });
  const activation = f.controller.setEnabled(true); await f.clock.advance(200); await activation; await settleMicrotasks();
  let state = f.controller.getState();
  assert.equal(state.status, 'aligning', 'no alignment without a qualified clock');
  assert.equal(state.diagnostics.clock.active, null);
  assert.equal(state.diagnostics.clockFailures, 1);
  assert.equal(state.diagnostics.lastClockAttempt.result, 'Load failed');
  assert.equal(f.audio.plays.filter(play => String(play.src).includes('/audio/')).length, 0, 'no song before a qualified clock');
  mode = 'abort';
  const before = clockCalls(f);
  await f.clock.advance(limits.clockRetryMs + 100); await settleMicrotasks();
  state = f.controller.getState();
  assert.ok(clockCalls(f) > before, 'a backed-off retry runs');
  assert.equal(state.diagnostics.clockFailures, 2);
  assert.equal(state.diagnostics.lastClockAttempt.result, 'aborted');
  assert.equal(state.diagnostics.lastClockAttempt.consecutiveFailures, 2);
  mode = 'ok';
  await f.clock.advance(4 * limits.clockRetryMs + 2000); await settleMicrotasks();
  state = f.controller.getState();
  assert.ok(state.diagnostics.clock.active, 'sampling recovers once requests succeed');
  assert.equal(state.diagnostics.clockFailures, 0);
  assert.deepEqual(unhandled, []);
});

test('pagehide aborts an in-flight clock round; it never applies, retries or calls back (CI-10d)', async t => {
  const unhandled = trackUnhandled(t);
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  const held = heldClock(f);
  void f.controller.setEnabled(true); await f.clock.advance(100);
  assert.ok(held.sent >= 1, 'a clock request is in flight');
  const calls = clockCalls(f), models = f.models.length;
  f.root.ownerDocument.defaultView.dispatchEvent(new Event('pagehide'));
  await settleMicrotasks();
  assert.equal(held.aborted, 1, 'the in-flight request is aborted');
  await f.clock.advance(120000); await settleMicrotasks();
  assert.equal(clockCalls(f), calls, 'no retry, follow-up or periodic re-sample after pagehide');
  assert.equal(f.models.length, models, 'zero callbacks after pagehide, including the cancelled activation tail');
  assert.equal(f.controller.getState().diagnostics.clock.active, null, 'the obsolete round never applies');
  assert.notEqual(f.controller.getState().diagnostics.lastClockAttempt.result, 'aborted', 'an obsolete round records no failure');
  assert.deepEqual(unhandled, []);
});

test('a bfcache pageshow (persisted) resumes clock sampling directly (CI-10d)', async t => {
  const unhandled = trackUnhandled(t);
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  const held = heldClock(f);
  void f.controller.setEnabled(true); await f.clock.advance(100);
  const view = f.root.ownerDocument.defaultView;
  view.dispatchEvent(new Event('pagehide')); await settleMicrotasks();
  await f.clock.advance(10000); await settleMicrotasks();
  const calls = clockCalls(f), models = f.models.length;
  assert.equal(f.controller.getState().diagnostics.clock.active, null);
  delayedClock(f, () => ({ rtt: 2 })); // the restored network answers normally
  const restored = new Event('pageshow'); Object.defineProperty(restored, 'persisted', { value: true });
  view.dispatchEvent(restored);
  await f.clock.advance(6000); await settleMicrotasks();
  const state = f.controller.getState();
  assert.ok(clockCalls(f) > calls, 'sampling restarts on bfcache restore');
  assert.ok(state.diagnostics.clock.active, 'the restored round qualifies a clock');
  assert.equal(state.diagnostics.lastClockAttempt.reason, 'pageshow');
  assert.ok(f.models.length > models, 'publishing resumes after pageshow');
  assert.ok(held.sent >= 1);
  assert.deepEqual(unhandled, []);
});

test('destroy during clock sampling: no further callback or request (CI-10d)', async t => {
  const unhandled = trackUnhandled(t);
  const f = fixture({ pacedClock: true });
  const held = heldClock(f);
  void f.controller.setEnabled(true); await f.clock.advance(100);
  assert.ok(held.sent >= 1);
  f.controller.destroy();
  const models = f.models.length, calls = clockCalls(f);
  await settleMicrotasks();
  await f.clock.advance(120000); await settleMicrotasks();
  assert.equal(held.aborted >= 1, true, 'destroy aborts the in-flight request');
  assert.equal(f.models.length, models, 'no onChange after destroy');
  assert.equal(clockCalls(f), calls, 'no request after destroy');
  assert.deepEqual(unhandled, []);
});

test('refresh discards a 700ms-biased wake-up exchange and spaces qualified samples before first sound', async t => {
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  delayedClock(f, i => i === 0 ? { rtt: 1400, stamp: f.clock.now() + 1400 } : { rtt: 2 });
  const activation = f.controller.setEnabled(true);
  await f.clock.advance(2100);
  assert.equal(f.audio.plays.filter(play => play.src.includes('/audio/')).length, 0, 'no song before qualification');
  await f.clock.advance(1500); await activation; await f.settle(0);
  const calls = f.calls.filter(call => call.url.includes('/clock'));
  assert.equal(calls.length, 9);
  assert.ok(calls.slice(2).every((call, i) => call.at - calls[i + 1].at >= 102));
  const state = f.controller.getState(), quality = state.diagnostics.clock.active;
  assert.equal(quality.offsetMs, 0);
  assert.equal(quality.rttMs, 2);
  assert.equal(quality.samples, 8);
  assert.equal(quality.warmupDiscarded, true);
  assert.equal(state.status, 'aligned');
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
  assert.equal(state.diagnostics.events.at(-1).clock.rttMs, 2);
});

test('unqualified wake-up probes stay silent and retry with bounded backoff', async t => {
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  delayedClock(f, () => ({ rtt: 80 }));
  const activation = f.controller.setEnabled(true);
  await f.clock.advance(2000); await activation;
  const failed = f.controller.getState();
  assert.equal(failed.status, 'aligning');
  assert.equal(failed.diagnostics.clock.active, null);
  assert.equal(failed.diagnostics.lastClockAttempt.acceptedSamples, 0);
  assert.equal(failed.diagnostics.lastClockAttempt.result, 'unqualified_clock');
  assert.equal(f.audio.plays.filter(play => play.src.includes('/audio/')).length, 0);
  delayedClock(f, () => ({ rtt: 2 }));
  const calls = f.calls.length;
  await f.clock.advance(4000);
  assert.equal(f.calls.length, calls, 'no tight retry loop before the five-second deadline');
  await f.clock.advance(2000);
  await f.settle(0);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.controller.getState().diagnostics.clock.active.rttMs, 2);
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
});

test('silent wake follow-up defers a new estimate until the next manual event without seeking', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const seeks = f.audio.seeks.length;
  delayedClock(f, () => ({ rtt: 0, offset: 100 }));
  await f.clock.advance(limits.clockFollowupMs + 100);
  let state = f.controller.getState();
  assert.equal(state.diagnostics.clock.active.offsetMs, 0);
  assert.equal(state.diagnostics.clock.pending.offsetMs, 100);
  assert.equal(f.audio.seeks.length, seeks);
  assert.equal(state.status, 'aligned');
  f.controller.setLeadMs(225); await f.settle();
  state = f.controller.getState();
  assert.equal(state.diagnostics.clock.active.offsetMs, 100);
  assert.equal(state.diagnostics.clock.pending, null);
  assert.equal(state.leadMs, 225);
  assert.ok(Math.abs(measuredErrorMs(f) - 100) <= 15, 'the candidate changes the target only at this event');
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('foreground sampling stays diagnostic until a playback event and does not interrupt audio', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  await f.clock.advance(limits.clockFollowupMs + 100);
  const seeks = f.audio.seeks.length, plays = f.audio.plays.length;
  f.root.ownerDocument.hidden = true; f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
  await f.clock.advance(3000);
  delayedClock(f, () => ({ rtt: 2, offset: 75 }));
  f.root.ownerDocument.hidden = false; f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
  await f.clock.advance(100);
  const state = f.controller.getState();
  assert.equal(state.diagnostics.clock.active.offsetMs, 0);
  assert.equal(state.diagnostics.clock.pending.offsetMs, 75);
  assert.equal(state.diagnostics.clock.pending.reason, 'foreground');
  assert.equal(f.audio.seeks.length, seeks);
  assert.equal(f.audio.plays.length, plays);
  assert.equal(f.audio.muted, false);
  assert.equal(state.status, 'aligned');
});

test('destroy cancels the interval between clock probes and cannot start a late source', async () => {
  const f = fixture({ pacedClock: true });
  const activation = f.controller.setEnabled(true);
  await f.clock.advance(50);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 1);
  f.controller.destroy();
  await f.clock.advance(5000); await activation;
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 1);
  assert.equal(f.audio.plays.filter(play => play.src.includes('/audio/')).length, 0);
  assert.equal(f.clock.timers.size, 0);
});

test('hiding invalidates an unfinished clock round and foreground restarts after the shared interval', async t => {
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  const activation = f.controller.setEnabled(true);
  await f.clock.advance(150);
  f.root.ownerDocument.hidden = true; f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
  await f.clock.advance(500); await activation;
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 2);
  assert.equal(f.controller.getState().diagnostics.clock.active, null);
  f.root.ownerDocument.hidden = false; f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
  await f.clock.advance(2400);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 11);
  await f.settle(0);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
});

test('disable and re-enable retain failed-clock backoff without losing its retry', async t => {
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  delayedClock(f, () => ({ rtt: 80 }));
  const activation = f.controller.setEnabled(true);
  await f.clock.advance(2000); await activation;
  await f.controller.setEnabled(false);
  delayedClock(f, () => ({ rtt: 2 }));
  await f.controller.setEnabled(true);
  const count = f.calls.filter(call => call.url.includes('/clock')).length;
  await f.clock.advance(4000);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, count);
  await f.clock.advance(2000);
  await f.settle(0);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
});

test('mount is idempotent and activation unlocks synchronously before clock/catalog I/O', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  assert.equal(f.mount(), f.controller);
  const pending = f.controller.setEnabled(true);
  assert.equal(f.audio.plays.length, 1);
  assert.ok(f.audio.plays[0].src.startsWith('blob:'));
  assert.equal(f.urls.created.length, 1, 'the blob is allocated synchronously in the click stack');
  assert.equal(f.audio.plays[0].muted, false, 'gesture unlock uses an unmuted element');
  assert.equal(f.calls.length, 0, 'network is deferred until after gesture unlock');
  assert.equal(f.controller.setEnabled(true), pending, 'pending activation is shared');
  assert.equal(f.urls.created.length, 1, 'duplicate activation never allocates another blob');
  await flush(); await pending; await f.settle(200);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 9, 'one discarded warm-up plus eight qualified probes');
  assert.equal(f.calls.filter(call => call.url.includes('/tracks')).length, 1);
  assert.equal(f.audio.preservesPitch, true);
  assert.equal(f.audio.muted, false);
  assert.ok(f.audio.plays.slice(1).every(play => play.muted), 'song starts remain muted until measured alignment');
  assert.equal(f.controller.getState().status, 'aligned');
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-9);
  assert.deepEqual(f.urls.revoked, [f.audio.plays[0].src], 'switching to the real track releases the unlock blob');
  assert.equal(f.urls.live.size, 0);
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

test('one- and three-second transition holds stay silent until the actual playing anchor', async t => {
  for (const delay of [1000, 3000]) for (const explicit of [false, true]) for (const seekDelay of [0, 200]) {
    const data = snapshot({ paused: true, intent: true, phase: 'ready-paused', position: 0 });
    if (explicit) data.player_status.anchor.transition_hold = true;
    const f = fixture({ initial: data, seekDelay }); t.after(() => f.controller.destroy()); await f.start();
    const positioned = f.audio.currentTime;
    await f.clock.advance(delay + 500);
    assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
    assert.equal(f.audio.currentTime, positioned, 'countdown and fade never extrapolate the held source');
    assert.equal(f.audio.plays.filter(play => !play.src.startsWith('blob:')).length, 0);
    const started = snapshot({ at: f.clock.now(), position: 0 }); started.state_revision = 2;
    started.player_status.anchor.transition_hold = false;
    f.setSnapshot(started); await f.settle(200);
    assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
    assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .015);
  }
});

test('20–499ms steady errors never stretch playback, seek periodically or flash aligning [D3]', async t => {
  for (const error of [.020, .050, .100, .300, .499]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    f.audio._time += error; // Independent media-clock drift, not an engine seek.
    const seeks = f.audio.seeks.length, models = f.models.length;
    await f.clock.advance(8000);
    f.audio.dispatchEvent(new Event('seeked')); f.audio.dispatchEvent(new Event('playing'));
    assert.equal(f.audio.seeks.length, seeks, `${error}s never causes a periodic correction`);
    assert.ok(f.audio.rateWrites.every(rate => rate === 1));
    assert.equal(f.controller.getState().status, 'aligned');
    assert.ok(f.models.slice(models).every(model => model.status !== 'aligning'));
    assert.equal(f.controller.getState().diagnostics.largeRealignments, 0);
  }
});

test('ordinary new progress anchors leave the running media clock untouched [D3]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.audio._time += .2;
  const seeks = f.audio.seeks.length;
  for (let i = 1; i <= 20; i++) {
    await f.clock.advance(1000);
    const data = snapshot({ at: f.clock.now(), position: 10 + (f.clock.now() - 1000) / 1000 + (i % 2 ? .02 : -.02) });
    data.state_revision = i + 1; data.player_status.status_sequence = i + 1;
    f.setSnapshot(data);
  }
  assert.equal(f.audio.seeks.length, seeks, 'new observation packets are not alignment triggers');
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
  assert.equal(f.controller.getState().status, 'aligned');
});

test('a stale successful estimate refreshes at real media start, while rapid Next reuses it', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const clockCalls = () => f.calls.filter(call => call.url.includes('/clock')).length;
  await f.clock.advance(70000);
  assert.equal(clockCalls(), 18, 'only the initial round and its one lifecycle follow-up run during steady playback');
  for (const generation of [2, 3]) {
    const next = snapshot({ at: f.clock.now(), position: 1, generation }); next.state_revision = generation;
    f.setSnapshot(next); await flush(); await f.settle(200);
    assert.equal(clockCalls(), 27, 'the first new song refreshes once; the rapid next song reuses it');
    assert.equal(f.controller.getState().diagnostics.clock.active.reason, 'start_stale');
    assert.equal(f.controller.getState().status, 'aligned');
    assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .031);
  }
});

test('an old estimate is silently refreshed during the next song hold and applied at actual start', async t => {
  const f = fixture({ pacedClock: true }); t.after(() => f.controller.destroy());
  const activation = f.controller.setEnabled(true); await f.clock.advance(1300); await activation;
  await f.clock.advance(70000);
  const held = snapshot({ at: f.clock.now(), position: 0, generation: 2, paused: true, intent: true, phase: 'ready-paused' });
  held.player_status.anchor.transition_hold = true;
  const before = f.controller.getState().diagnostics.clock.active.sampledAt;
  f.setSnapshot(held); await f.clock.advance(1000);
  const waiting = f.controller.getState();
  assert.equal(f.audio.paused, true);
  assert.equal(f.audio.muted, true);
  assert.equal(waiting.diagnostics.clock.pending.reason, 'transition_hold');
  assert.equal(waiting.diagnostics.clock.active.sampledAt, before);
  f.setSnapshot(snapshot({ at: f.clock.now(), position: 0, generation: 2 }));
  await f.settle();
  const playing = f.controller.getState();
  assert.equal(playing.status, 'aligned');
  assert.ok(playing.diagnostics.clock.active.sampledAt > before);
  assert.equal(playing.diagnostics.clock.active.reason, 'transition_hold');
  assert.equal(playing.diagnostics.clock.pending, null);
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
});

test('a large unexpected jump gets one logged fallback and cannot become a seek loop [D3]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.audio._time += .75;
  const descriptor = Object.getOwnPropertyDescriptor(SimulatedAudio.prototype, 'currentTime');
  Object.defineProperty(f.audio, 'currentTime', { configurable: true,
    get() { return descriptor.get.call(this); }, set(value) { this.seeks.push(value); } });
  const seeks = f.audio.seeks.length;
  await f.clock.advance(6000);
  // The swallowed seek leaves the clock 750ms from its target, an intercept
  // outside the accepted bounds: the window is invalid, so the event ends
  // unverified without spending its follow-up, and never retries periodically.
  assert.equal(f.audio.seeks.length, seeks + 1, 'one event seek; an invalid intercept never triggers a follow-up or a periodic retry');
  assert.equal(f.controller.getState().diagnostics.lastEvent.result, 'unverified');
  assert.equal(f.controller.getState().diagnostics.largeRealignments, 1);
  assert.equal(f.controller.getState().diagnostics.lastLargeRealignment.reason, 'unannounced_jump');
  assert.equal(f.controller.getState().diagnostics.lastLargeRealignment.errorMs, 750);
  delete f.audio.currentTime;
  f.controller.setLeadMs(225); await f.clock.advance(2000);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-8);
  f.audio._time -= .8; await f.clock.advance(1000);
  assert.equal(f.controller.getState().diagnostics.largeRealignments, 2, 'a later distinct jump can recover after returning in band');
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('a Host trajectory jump aligns once on the new anchor without waiting for the local timer [D3]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const seeks = f.audio.seeks.length, data = snapshot({ at: f.clock.now(), position: 30 }); data.state_revision++;
  f.setSnapshot(data);
  assert.equal(f.audio.seeks.length, seeks + 1);
  assert.ok(Math.abs(f.audio.currentTime - 30.2) < 1e-8);
  assert.equal(f.controller.getState().diagnostics.lastLargeRealignment.reason, 'host_jump');
  await f.clock.advance(8000);
  assert.equal(f.audio.seeks.length, seeks + 1);
});

test('a small manual lead change seeks immediately and persists unchanged across songs [D3]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const seeks = f.audio.seeks.length;
  f.controller.setLeadMs(225);
  assert.equal(f.audio.seeks.length, seeks + 1);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-8);
  f.controller.setLeadMs(225); await f.clock.advance(3000);
  assert.equal(f.audio.seeks.length, seeks + 1, 'same compensation and later ticks do not seek again');
  const next = snapshot({ at: f.clock.now(), position: 1, generation: 2 });
  next.state_revision = 2; f.setSnapshot(next); await flush(); await f.settle(200);
  assert.equal(f.controller.getState().leadMs, 225);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .031);
  assert.equal(JSON.parse([...f.storage.values()][0]).leadMs, 225);
});

test('startup measures once using a lead change received while play is pending [D3]', async t => {
  const f = fixture({ delay: 400 }); t.after(() => f.controller.destroy());
  await f.controller.setEnabled(true); await f.clock.advance(100); f.controller.setLeadMs(225);
  await f.settle(300);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-8);
  assert.equal(f.audio.seeks.length, 1, 'one running seek uses the latest lead after actual startup');
  f.audio.dispatchEvent(new Event('seeked')); f.audio.dispatchEvent(new Event('playing')); await f.clock.advance(8000);
  assert.equal(f.audio.seeks.length, 1, 'seeked and repeated playing cannot spend another startup correction');
});

test('an asynchronous event seek settles once and then keeps aligned without chasing drift [D3]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const descriptor = Object.getOwnPropertyDescriptor(SimulatedAudio.prototype, 'currentTime');
  Object.defineProperty(f.audio, 'currentTime', { configurable: true,
    get() { return descriptor.get.call(this); },
    set(value) {
      descriptor.set.call(this, value); this.seeking = true;
      f.clock.setTimeout(() => { this.seeking = false; this.dispatchEvent(new Event('seeked')); }, 50);
    } });
  const seeks = f.audio.seeks.length;
  f.controller.setLeadMs(225);
  assert.equal(f.controller.getState().status, 'aligning', 'a real pending event seek has an alignment notice');
  await f.settle(50);
  assert.equal(f.controller.getState().status, 'aligned');
  f.audio._time += .1; await f.clock.advance(5000);
  assert.equal(f.audio.seeks.length, seeks + 1, 'seeked consumes the event without periodic follow-up seeks');
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

function measuredErrorMs(f) {
  // W1's actual media - fixed user lead - independently projected Host clock.
  const anchor = f.snapshot().player_status.anchor;
  const host = anchor.audio_time + (anchor.paused ? 0 : (f.clock.now() - anchor.host_mono_ms) / 1000);
  return (f.audio.currentTime - f.controller.getState().leadMs / 1000 - host) * 1000;
}

test('a delayed first rendered block and clock sawtooth are measured before the single event correction', async t => {
  const errors = [];
  // Recorded leads were +15..+29ms. The single correction requires a window
  // median strictly above 15ms, so the low case sits just above it (16).
  for (const seekDelay of [0, 200]) for (const advance of [16, 29]) {
    const f = fixture({ delay: 300, seekDelay }); t.after(() => f.controller.destroy());
    // W1 trace: playing/seeked first expose the requested position, then the
    // first rendered block changes the clock origin. The initial play and a
    // running seek need not have the same clock-origin error.
    f.audio.mediaClockShape = (ms, kind) => ms < 240 ? 0
      : kind === 'play' ? -40 : advance + (((ms - 240) % 23.2) / 23.2 * 2 - 1) * 9;
    await f.start();
    assert.equal(f.controller.getState().status, 'aligned');
    const diagnostic = f.controller.getState().diagnostics;
    assert.equal(diagnostic.lastEvent.correctionCount, 1);
    assert.equal(f.audio.seeks.length, 2, 'one running primary seek and one correction');
    assert.ok(Math.abs(diagnostic.seekDelayEstimateMs - seekDelay) < 1e-6, 'physical seek delay stays separate from clock advance');
    assert.ok(diagnostic.lastEvent.measurements.every(window => window.elapsedMs >= 500 || window.timeupdates >= 2));
    assert.equal(f.controller.getState().leadMs, 200);
    assert.ok(f.audio.rateWrites.every(rate => rate === 1));
    const seeks = f.audio.seeks.length;
    for (let i = 0; i < 26; i++) {
      await f.clock.advance(307);
      errors.push({ seekDelay, advance, errorMs: measuredErrorMs(f) });
    }
    assert.equal(f.audio.seeks.length, seeks, 'the event must finish rather than chase its residual');
    for (const lead of [225, 250, 200]) {
      const before = f.audio.seeks.length;
      f.controller.setLeadMs(lead); await f.settle(0);
      errors.push({ seekDelay, advance, errorMs: measuredErrorMs(f) });
      const state = f.controller.getState();
      assert.equal(state.leadMs, lead);
      assert.ok(f.audio.seeks.length <= before + 2);
      assert.ok(Math.abs(state.diagnostics.seekCompensationMs - (seekDelay - advance)) < 3,
        'already applied compensation is not counted again in the next estimate');
    }
  }
  assert.ok(errors.every(sample => Math.abs(sample.errorMs) <= 15), JSON.stringify(errors));
});

// Recorded W1 Chromium traces (WSL headless, AudioContext-routed Remote): media
// time minus wall time in ms after a running seek, keyed by ms since the seek.
// 872f808: the clock holds a constant -40.6ms for ~520ms, then steps back to the
// steady intercept; accepting that plateau made the engine compensate +40ms
// and play ~+45ms ahead (round 1). 78c98fe (d3-initial-seek0/200.json,
// timeupdate instants): the first rendered block moves the clock ahead instead.
const RECORDED_SEEK_CLOCKS = {
  '872f808 seek0': [[20,-0.4],[40,-20.4],[60,-40.4],[80,-40.5],[100,-40.6],[120,-40.6],[140,-40.5],[160,-40.6],[180,-40.6],[200,-40.6],[220,-40.5],[240,-40.5],[260,-40.6],[280,-40.5],[300,-40.5],[320,-40.6],[340,-40.6],[360,-40.6],[380,-40.5],[400,-40.5],[420,-40.6],[440,-40.5],[460,-40.6],[480,-40.7],[500,-40.6],[520,-40.6],[540,1.2],[560,-0.1],[580,1.1],[600,2.6],[620,1.2],[640,2.6],[720,-0.1],[820,1.2],[920,-0.1],[1020,1.1],[1120,-0.1],[1220,3.8],[1320,2.6],[1420,3.9],[1520,2.6],[1620,1.2],[1720,2.5],[1820,1.2],[1920,2.6],[2020,1.1],[2120,2.5],[2220,1.2],[2320,2.6],[2420,1.2],[2520,2.5],[2620,1.1],[2720,-0.1],[2820,1.2],[2920,-0.1]],
  '872f808 seek200': [[20,-0.5],[40,-20.4],[60,-40.4],[80,-40.5],[100,-40.5],[120,-40.5],[140,-40.5],[160,-40.5],[180,-40.5],[200,-40.5],[220,-40.5],[240,-40.5],[260,-40.5],[280,-40.5],[300,-40.5],[320,-40.5],[340,-40.5],[360,-40.4],[380,-40.5],[400,-40.4],[420,-40.5],[440,-40.6],[460,-40.5],[480,-40.5],[500,-40.5],[520,-40.5],[540,1.2],[560,5.2],[580,9.2],[600,-10.8],[620,-9.4],[640,-5.4],[720,7.9],[820,1.2],[920,-5.4],[1020,8.1],[1120,2.6],[1220,-4.1],[1320,-10.8],[1420,3.9],[1520,-2.8],[1620,-9.4],[1720,5.2],[1820,-1.5],[1920,-8.1],[2020,9.2],[2120,-0.1],[2220,-6.8],[2320,9.2],[2420,3.9],[2520,-5.3],[2620,-12],[2720,5.2],[2820,-1.4],[2920,-10.8]],
  '78c98fe seek0': [[1,-0.4],[269,28.8],[529,24.7],[799,10.4],[1059,30.8],[1329,14.1],[1590,30.9],[1859,20.2],[2129,27.5],[2389,23.4],[2659,29.5],[2919,26.7],[3189,12.7],[3449,29.4],[3719,16.2],[3980,10.4],[4249,19.5],[4519,29.5],[4779,25.4],[5049,22.1],[5309,28.8],[5579,14.7]],
  '78c98fe seek200': [[1,-0.4],[262,14.5],[530,2],[800,9.3],[1060,5.3],[1330,15.3],[1590,11.3],[1860,18.8],[2121,13.9],[2390,0.6],[2660,8],[2920,4],[3190,11.3],[3450,7.3],[3720,17.3],[3980,10.5],[4250,19.8],[4512,15.2],[4780,0],[5050,10],[5310,6.1],[5580,13.3]],
};
const STEADY_FROM_MS = 600;
function recordedClock(points) {
  const last = points[points.length - 1][0];
  return ms => {
    const at = ms <= last ? ms : STEADY_FROM_MS + ((ms - STEADY_FROM_MS) % (last - STEADY_FROM_MS));
    let value = 0;
    for (const [time, offset] of points) { if (time > at) break; value = offset; }
    return value;
  };
}

test('recorded Chromium post-seek clocks: the transient is never measured and compensation follows the steady intercept', async t => {
  for (const [name, points] of Object.entries(RECORDED_SEEK_CLOCKS)) for (const seekDelay of [0, 200]) {
    const label = `${name}, injected seek delay ${seekDelay}ms`;
    const steady = points.filter(([ms]) => ms >= STEADY_FROM_MS).map(([, offset]) => offset).sort((a, b) => a - b);
    const steadyMedian = steady[Math.floor(steady.length / 2)];
    const f = fixture({ delay: 300, seekDelay }); t.after(() => f.controller.destroy());
    const shape = recordedClock(points);
    f.audio.mediaClockShape = (ms, kind) => kind === 'seek' ? shape(ms) : 0;
    await f.start();
    const diagnostic = f.controller.getState().diagnostics;
    assert.equal(diagnostic.lastEvent.result, 'measured', label);
    assert.ok(diagnostic.lastEvent.correctionCount <= 1, label);
    assert.ok(diagnostic.lastEvent.measurements.length > 0
      && diagnostic.lastEvent.measurements.every(window => window.timeupdates >= 2 && window.settledMs >= 192), `${label}: settled windows only`);
    // Direction lock: media ahead of wall (positive steady offset) must seek
    // earlier, a lagging clock later. The -40.6ms plateau must not be learned.
    assert.ok(Math.abs(diagnostic.seekCompensationMs - (seekDelay - steadyMedian)) <= 12,
      `${label}: compensation ${diagnostic.seekCompensationMs} follows the steady intercept ${steadyMedian}`);
    const errors = [];
    for (let i = 0; i < 26; i++) { await f.clock.advance(307); errors.push(measuredErrorMs(f)); }
    const mean = errors.reduce((sum, value) => sum + value, 0) / errors.length;
    assert.ok(Math.abs(mean) <= 10, `${label}: steady mean error ${mean.toFixed(1)}ms: ${JSON.stringify(errors.map(Math.round))}`);
    if (name.startsWith('872f808')) assert.ok(errors.every(error => Math.abs(error) <= 15), `${label}: ${JSON.stringify(errors.map(Math.round))}`);
    assert.ok(f.audio.rateWrites.every(rate => rate === 1), label);
  }
});

test('a silent element clock offset (W1 Chromium: -40.6ms while muted) is never measured or learned', async t => {
  // Recorded at 872f808 and confirmed with volume=0: the plateau ends 15-25ms
  // after output is restored (at 540, 740 or 1520ms, whenever unmute happened).
  for (const seekDelay of [0, 200]) {
    const f = fixture({ delay: 300, seekDelay }); t.after(() => f.controller.destroy());
    f.audio.silentClockOffsetMs = 40.6; f.audio.volumeWritable = true;
    const outputs = [];
    const record = () => outputs.push({ muted: f.audio.muted, volume: f.audio.volume, status: f.controller.getState().status });
    f.audio.addEventListener('timeupdate', record);
    await f.start();
    const diagnostic = f.controller.getState().diagnostics;
    assert.equal(diagnostic.lastEvent.result, 'measured');
    const verifying = outputs.filter(output => output.status === 'aligning');
    assert.ok(verifying.length > 0 && verifying.every(output => !output.muted && output.volume === limits.verifyVolume),
      'verification runs inaudibly but not exactly silent');
    assert.equal(f.audio.muted, false);
    assert.equal(f.audio.volume, 1, 'the listening volume is restored after the event');
    assert.ok(Math.abs(diagnostic.seekCompensationMs - seekDelay) <= 3,
      `${seekDelay}ms: compensation ${diagnostic.seekCompensationMs} must not include the silent-clock offset`);
    const errors = [];
    for (let i = 0; i < 26; i++) { await f.clock.advance(307); errors.push(measuredErrorMs(f)); }
    assert.ok(errors.every(error => Math.abs(error) <= 15), `${seekDelay}ms: ${JSON.stringify(errors.map(Math.round))}`);
    // A later event reuses the learned compensation without drifting by the offset.
    const data = snapshot({ at: f.clock.now(), position: 60 }); data.state_revision = f.snapshot().state_revision + 1; f.setSnapshot(data);
    await f.settle(1000);
    for (let i = 0; i < 10; i++) { await f.clock.advance(307); assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${seekDelay}ms later event: ${measuredErrorMs(f)}`); }
    assert.ok(f.audio.rateWrites.every(rate => rate === 1));
    assert.equal(f.audio.volume, 1);
  }
  // Read-only volume (iOS): verification falls back to muted output.
  const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
  const pending = f.controller.setEnabled(true); await flush(); await pending; await f.clock.advance(400);
  assert.equal(f.controller.getState().status, 'aligning');
  assert.equal(f.audio.muted, true);
  assert.deepEqual(f.audio.volumeWrites, []);
  await f.settle();
  assert.equal(f.audio.muted, false);
});

test('a clock below its landing line is never a correction basis: the event ends unverified without a seek', async t => {
  // W1 WebKit: -100ms for more than 1.5s, which later stepped to +80ms.
  const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
  f.audio.mediaClockShape = (ms, kind) => kind === 'seek' && ms >= 40 ? -100 : 0;
  await f.start();
  const state = f.controller.getState(), event = state.diagnostics.lastEvent;
  assert.equal(event.result, 'unverified');
  assert.equal(event.correctionCount, 0);
  assert.equal(f.audio.seeks.length, 1, 'only the primary positioning seek');
  assert.equal(state.diagnostics.seekCompensationMs ?? null, null, 'nothing is learned from the transient');
  assert.equal(f.audio.muted, false, 'output is restored');
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

const earPlays = f => f.audio.plays.filter(play => String(play.src).includes('/audio/'));
const audibleOutput = f => !f.audio.paused && !f.audio.muted && f.audio.volume > limits.verifyVolume;

test('a negative lead before the song start stays silent until the start, then starts with one event (review 1)', async t => {
  // Host just started (0.5s) and the device lead is -5000ms: the ear position
  // is negative until Host 4.5s. An unverified event must not release output.
  const f = fixture({ delay: 0, initial: snapshot({ at: 0, position: .5 }) }); t.after(() => f.controller.destroy());
  f.audio.volumeWritable = true;
  f.controller.setLeadMs(-5000);
  const pending = f.controller.setEnabled(true); await flush(); await pending;
  const before = [];
  while (f.clock.now() < 4400) { await f.clock.advance(100); before.push({ at: f.clock.now(), audible: audibleOutput(f), playing: !f.audio.paused }); }
  assert.ok(before.every(sample => !sample.audible && !sample.playing), `nothing plays before the start: ${JSON.stringify(before.filter(s => s.playing || s.audible))}`);
  assert.equal(earPlays(f).length, 0);
  assert.equal(f.controller.getState().status, 'aligning');
  await f.clock.advance(300); await f.settle(0);
  assert.ok(earPlays(f).length >= 1 && earPlays(f).every(play => play.at >= 4500), 'playback starts at the song start');
  assert.equal(f.controller.getState().status, 'aligned');
  assert.ok(audibleOutput(f));
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${measuredErrorMs(f)}`);
  const seeks = f.audio.seeks.length;
  await f.clock.advance(10000);
  assert.equal(f.audio.seeks.length, seeks, 'no periodic seek after the start event');
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('lowering the lead below the song start silences output until the start is reached (review 1)', async t => {
  const f = fixture({ delay: 0, initial: snapshot({ at: 0, position: 0 }) }); t.after(() => f.controller.destroy());
  f.audio.volumeWritable = true;
  await f.start();
  assert.ok(audibleOutput(f));
  const at = f.clock.now(); // Host position ~ at/1000 s; with -5000ms the start is at Host 5s
  f.controller.setLeadMs(-5000); await flush();
  const during = [];
  while (f.clock.now() < 4900) { await f.clock.advance(100); during.push(audibleOutput(f)); }
  assert.ok(at < 4000 && during.length > 0 && during.every(audible => !audible), 'silent until the start');
  await f.clock.advance(200); await f.settle(0);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.ok(audibleOutput(f));
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${measuredErrorMs(f)}`);
});

test('a start that never sees two distinct timeupdates ends unverified and hands output back (review 2)', async t => {
  for (const manual of [0, 1]) {
    const f = fixture({ delay: 0 }); t.after(() => f.controller.destroy());
    f.audio.volumeWritable = true; f.audio.volume = .6; f.audio.timeupdateMs = 0;
    const pending = f.controller.setEnabled(true); await flush(); await pending;
    for (let i = 0; i < manual; i++) { await f.clock.advance(300); f.audio.dispatchEvent(new Event('timeupdate')); }
    // Start wait 2.5s, then the positioning seek's own 2.5s wait.
    await f.clock.advance(2 * limits.seekProbeLimitMs + 500);
    const state = f.controller.getState();
    assert.equal(state.diagnostics.positioningPending, false, `${manual}: the event is bounded`);
    assert.equal(state.diagnostics.lastEvent.result, 'unverified');
    assert.equal(state.diagnostics.lastEvent.correctionCount, 0);
    assert.equal(state.diagnostics.events.length, 1, 'no recovery event follows: output is released at the target');
    assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `positioned before release: ${measuredErrorMs(f)}`);
    assert.equal(state.diagnostics.seekCompensationMs ?? null, null, 'nothing learned');
    assert.equal(f.audio.volume, .6, 'the user volume is restored');
    assert.equal(f.audio.muted, false);
  }
});

test('an intercept rejected by the bounds is an invalid window: no correction, no learning (review 3)', async t => {
  // Physical seek 0ms, then the media reading runs +120ms ahead of its target:
  // intercept -120ms is outside [-100, 2000] and must not drive a correction.
  const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
  f.audio.mediaClockShape = (ms, kind) => kind === 'seek' ? 120 : 0;
  await f.start();
  let state = f.controller.getState();
  assert.equal(state.diagnostics.lastEvent.result, 'unverified');
  assert.equal(state.diagnostics.lastEvent.correctionCount, 0);
  assert.equal(f.audio.seeks.length, 1, 'only the primary seek');
  assert.equal(state.diagnostics.seekCompensationMs ?? null, null);
  // Partly invalid: only the samples with a valid intercept form the window.
  const g = fixture({ delay: 300 }); t.after(() => g.controller.destroy());
  g.audio.mediaClockShape = (ms, kind) => kind === 'seek' && Math.floor(ms / 40) % 2 ? 120 : 0;
  await g.start();
  state = g.controller.getState();
  assert.ok(state.diagnostics.lastEvent.correctionCount <= 1);
  assert.ok(!Number.isFinite(state.diagnostics.seekCompensationMs) || state.diagnostics.seekCompensationMs > -limits.maxSeekClockAdvanceMs,
    'a rejected intercept is never learned');
  // A seek slower than maxSeekDelayMs never yields a measurement either.
  const h = fixture({ delay: 300, seekDelay: limits.maxSeekDelayMs + 400 }); t.after(() => h.controller.destroy());
  const pending = h.controller.setEnabled(true); await flush(); await pending; await h.clock.advance(6000);
  state = h.controller.getState();
  assert.equal(state.diagnostics.lastEvent.result, 'unverified');
  assert.equal(state.diagnostics.lastEvent.correctionCount, 0);
  assert.equal(state.diagnostics.seekCompensationMs ?? null, null);
});

test('a 20ms latency change is corrected with this window, not a smoothed old estimate (review 3, EMA)', async t => {
  const f = fixture({ delay: 73, seekDelay: 0 }); t.after(() => f.controller.destroy()); await f.start();
  f.audio.seekDelay = 20;
  const data = snapshot({ at: f.clock.now(), position: 60 }); data.state_revision = f.snapshot().state_revision + 1; f.setSnapshot(data);
  await f.settle(1000);
  const event = f.controller.getState().diagnostics.lastEvent;
  assert.equal(event.result, 'measured');
  assert.ok(Math.abs(event.finalErrorMs) <= 5, `final ${event.finalErrorMs}`);
  assert.ok(Math.abs(measuredErrorMs(f)) <= 5, `${measuredErrorMs(f)}`);
});

test('the user volume is kept: never raised from 0 or tiny values, changes during verification win (review 4)', async t => {
  for (const initial of [0, .00005, .6]) {
    const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
    f.audio.volumeWritable = true; f.audio.volume = initial;
    const seen = [];
    f.audio.addEventListener('timeupdate', () => seen.push(f.audio.volume));
    await f.start();
    assert.ok(seen.every(volume => volume <= Math.max(initial, limits.verifyVolume)), `${initial}: never raised during verification`);
    assert.equal(f.audio.volume, initial, `${initial}: restored exactly`);
  }
  for (const change of [.3, 0]) {
    const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
    f.audio.volumeWritable = true; f.audio.volume = .6;
    const pending = f.controller.setEnabled(true); await flush(); await pending; await f.clock.advance(400);
    assert.equal(f.controller.getState().status, 'aligning');
    f.audio.volume = change; f.audio.dispatchEvent(new Event('volumechange'));
    assert.ok(f.audio.volume <= limits.verifyVolume || f.audio.muted, `${change}: verification stays inaudible`);
    await f.settle();
    assert.equal(f.audio.volume, change, `${change}: the change made during verification is kept`);
  }
  for (const end of ['destroy', 'disable']) {
    const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
    f.audio.volumeWritable = true; f.audio.volume = .6;
    const pending = f.controller.setEnabled(true); await flush(); await pending; await f.clock.advance(400);
    assert.equal(f.audio.volume, limits.verifyVolume);
    if (end === 'destroy') f.controller.destroy(); else await f.controller.setEnabled(false);
    assert.equal(f.audio.volume, .6, `${end} restores the user volume`);
  }
});

test('a native seek slower than the probe limit keeps output silent until it lands, then realigns and releases (round 2 A)', async t => {
  for (const seekDelay of [3000, 5000]) {
    const f = fixture({ delay: 300, seekDelay }); t.after(() => f.controller.destroy());
    f.audio.volumeWritable = true;
    const pending = f.controller.setEnabled(true); await flush(); await pending;
    // Past the 2.5s limit, the primary seek is still in flight.
    await f.clock.advance(limits.seekProbeLimitMs + 1000);
    assert.equal(f.audio.seeking, true, `${seekDelay}: still seeking`);
    assert.equal(f.controller.getState().diagnostics.lastEvent.result, 'unverified');
    assert.equal(f.controller.getState().status, 'aligning', `${seekDelay}: not shown as aligned while silent`);
    assert.ok(!audibleOutput(f), `${seekDelay}: silent while the seek is in flight`);
    await f.clock.advance(3 * seekDelay + 3000);
    const state = f.controller.getState();
    assert.equal(state.diagnostics.positioningPending, false);
    assert.equal(state.status, 'aligned', `${seekDelay}: final status`);
    assert.ok(audibleOutput(f), `${seekDelay}: output restored`);
    assert.equal(f.audio.volume, 1);
    assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${seekDelay}: ${measuredErrorMs(f)}`);
    assert.ok(Math.abs(state.diagnostics.lateSeekDelayMs - seekDelay) <= 50, 'the late landing measured the physical delay');
    assert.ok(state.diagnostics.events.every(event => event.correctionCount <= 1), 'at most one correction per event');
    assert.ok(state.diagnostics.events.some(event => event.lateRetry), 'one fresh realignment event after the late landing');
    const seeks = f.audio.seeks.length;
    await f.clock.advance(15000);
    assert.equal(f.audio.seeks.length, seeks, `${seekDelay}: no further or periodic seeks`);
    assert.ok(audibleOutput(f));
    assert.ok(f.audio.rateWrites.every(rate => rate === 1));
  }
});

test('a sudden slow seek in an established session is retried with its measured delay, not a stale intercept (round 3 1)', async t => {
  for (const slow of [5000, 3000]) {
    const f = fixture({ delay: 300, seekDelay: 0 }); t.after(() => f.controller.destroy());
    f.audio.volumeWritable = true;
    await f.start();
    assert.ok(Number.isFinite(f.controller.getState().diagnostics.seekCompensationMs), 'a session intercept exists');
    const realignments = f.controller.getState().diagnostics.largeRealignments, seeks = f.audio.seeks.length;
    f.audio.seekDelay = slow;
    // A small lead change is an ordinary event, not a Host jump: any >=500ms
    // fallback counted below can only come from the late landing itself.
    f.controller.setLeadMs(250);
    const leaks = [];
    for (let i = 0; i < (3 * slow + 6000) / 100; i++) {
      await f.clock.advance(100);
      if (audibleOutput(f) && Math.abs(measuredErrorMs(f)) > 15) leaks.push(Math.round(measuredErrorMs(f)));
    }
    const state = f.controller.getState();
    assert.deepEqual(leaks, [], `${slow}: never audible while off target`);
    assert.equal(state.diagnostics.positioningPending, false);
    assert.equal(state.status, 'aligned');
    assert.ok(audibleOutput(f));
    assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${slow}: ${measuredErrorMs(f)}`);
    assert.equal(f.audio.seeks.length, seeks + 2, `${slow}: the late seek and one retry pre-compensated by the measured delay; the retry does not time out again`);
    assert.equal(state.diagnostics.largeRealignments, realignments, `${slow}: no >=500ms fallback`);
    await f.clock.advance(15000);
    assert.equal(f.audio.seeks.length, seeks + 2, 'no further seeks');
  }
});

test('a late correction seek keeps the Host event budget: at most one extra correction in total (round 3 2)', async t => {
  const f = fixture({ delay: 300, seekDelay: 0 }); t.after(() => f.controller.destroy());
  f.audio.volumeWritable = true;
  await f.start();
  const corrections = f.controller.getState().diagnostics.positioningCorrections, firstEvent = f.controller.getState().diagnostics.events.length;
  // The event primary lands 40ms late (forcing a correction); that correction
  // seek itself then takes 5s, past the probe limit.
  const descriptor = Object.getOwnPropertyDescriptor(SimulatedAudio.prototype, 'currentTime');
  const base = f.audio.seeks.length;
  Object.defineProperty(f.audio, 'currentTime', { configurable: true, get() { return descriptor.get.call(this); },
    set(value) { this.seekDelay = this.seeks.length === base ? 40 : 5000; descriptor.set.call(this, value); } });
  const data = snapshot({ at: f.clock.now(), position: 60 }); data.state_revision = f.snapshot().state_revision + 1; f.setSnapshot(data);
  await f.clock.advance(25000);
  const state = f.controller.getState(), events = state.diagnostics.events.slice(firstEvent);
  assert.equal(state.diagnostics.positioningCorrections - corrections, 1, 'one extra correction for the Host event');
  assert.ok(events.reduce((sum, event) => sum + event.correctionCount, 0) <= 1, JSON.stringify(events.map(event => [event.reason, event.correctionCount])));
  assert.ok(events.some(event => event.lateRetry && event.correctionInherited), 'the retry inherits the spent budget');
  assert.equal(state.status, 'aligned');
  assert.ok(audibleOutput(f));
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('only a window median beyond 15ms triggers the single correction, not its envelope (round 3 3)', async t => {
  // W1 0ms first events: primary medians +8.1 and -13.3 with envelopes past
  // 15ms were corrected to -21.0 and +13.8. A sawtooth of +-10ms around such a
  // median must now be accepted without a correction.
  for (const center of [8.1, -13.3]) {
    const f = fixture({ delay: 300 }); t.after(() => f.controller.destroy());
    f.audio.mediaClockShape = (ms, kind) => kind === 'seek' ? center + ((ms % 75) / 75 * 2 - 1) * 10 : 0;
    await f.start();
    const event = f.controller.getState().diagnostics.lastEvent;
    assert.equal(event.result, 'measured');
    assert.ok(Math.max(Math.abs(event.finalErrorMinMs), Math.abs(event.finalErrorMaxMs)) > 15, `${center}: the envelope does exceed 15ms`);
    assert.ok(Math.abs(event.finalErrorMs - center) <= 3, `${center}: median ${event.finalErrorMs}`);
    assert.equal(event.correctionCount, 0, `${center}: no correction for a median within 15ms`);
    assert.equal(f.audio.seeks.length, 1, 'only the primary positioning seek');
  }
  // A median beyond 15ms (W1 200ms first event: about -200ms) corrects exactly once.
  const f = fixture({ delay: 300, seekDelay: 200 }); t.after(() => f.controller.destroy());
  await f.start();
  const event = f.controller.getState().diagnostics.lastEvent;
  assert.equal(event.correctionCount, 1);
  assert.equal(f.audio.seeks.length, 2);
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('playing and duplicate timeupdate events cannot accept the seek before a stable observation window', async t => {
  const f = fixture({ delay: 0 }); t.after(() => f.controller.destroy());
  f.audio.timeupdateMs = 0; // timeupdates are dispatched explicitly below
  await f.controller.setEnabled(true); await f.clock.advance(300);
  assert.equal(f.controller.getState().status, 'aligning');
  assert.equal(f.audio.muted, true);
  for (let i = 0; i < 4; i++) {
    f.audio.dispatchEvent(new Event('playing')); f.audio.dispatchEvent(new Event('timeupdate'));
  }
  assert.equal(f.controller.getState().status, 'aligning', 'repeated events at one media instant count once');
  await f.clock.advance(2000);
  assert.equal(f.controller.getState().status, 'aligning', 'elapsed time alone never qualifies a window');
  assert.equal(f.audio.muted, true, 'output stays silent until the event is measured');
  // Two distinct timeupdates end the start phase (positioning seek), two more
  // after landing start the window.
  for (let i = 0; i < 4; i++) { f.audio.dispatchEvent(new Event('timeupdate')); await f.clock.advance(60); }
  assert.equal(f.controller.getState().status, 'aligning', 'two distinct timeupdates start the window but do not measure');
  assert.equal(f.controller.getState().diagnostics.positioningPending, true);
  await f.clock.advance(limits.seekStableWindowMs);
  const event = f.controller.getState().diagnostics.lastEvent;
  assert.equal(f.controller.getState().status, 'aligned', 'a stable window after the settle point is accepted');
  assert.equal(event.result, 'measured');
  assert.ok(event.measurements.every(window => window.timeupdates >= 2 && window.settledMs >= 192));
  assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
});

test('desktop and 200ms phone seek latency finish each event within 15ms using at most one follow-up', async t => {
  for (const seekDelay of [0, 200]) {
    const f = fixture({ delay: 73, seekDelay }); t.after(() => f.controller.destroy()); await f.start();
    assert.equal(f.controller.getState().status, 'aligned');
    assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${seekDelay}ms startup: ${measuredErrorMs(f)}`);
    assert.equal(f.audio.seeks.length, seekDelay ? 2 : 1, 'only a measured seek error requires the single follow-up');
    for (const [index, latency] of [300, 100, 200].entries()) {
      f.audio.seekDelay = latency;
      // Every sample must be an explicit >=500ms Host trajectory jump,
      // independent of how long the previous verification window took.
      const data = snapshot({ at: f.clock.now(), position: 30 + index * 20 + latency / 100 });
      data.state_revision = f.snapshot().state_revision + 1; f.setSnapshot(data);
      const eventSeeks = f.audio.seeks.length;
      await f.settle(1000);
      assert.ok(Math.abs(measuredErrorMs(f)) <= 15, `${latency}ms seek: ${measuredErrorMs(f)}`);
      const event = f.controller.getState().diagnostics.lastEvent;
      assert.ok(event.correctionCount <= 1); assert.ok(f.audio.seeks.length <= eventSeeks + 1);
      assert.ok(Math.abs(event.finalErrorMs) <= 15);
    }
    const seeks = f.audio.seeks.length;
    await f.clock.advance(10000);
    assert.equal(f.audio.seeks.length, seeks, 'verification ends; steady playback never chases the remaining clock');
    assert.ok(f.audio.rateWrites.every(rate => rate === 1));
  }
});

test('seek delay estimates survive song changes while the manual device lead stays fixed', async t => {
  const f = fixture({ delay: 73, seekDelay: 200 }); t.after(() => f.controller.destroy()); await f.start();
  for (const [generation, latency] of [[2, 300], [3, 100]]) {
    f.audio.seekDelay = latency;
    const next = snapshot({ at: f.clock.now(), position: 1, generation }); next.state_revision = generation;
    f.setSnapshot(next); await flush(); await f.settle(1000);
    assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
    const diagnostics = f.controller.getState().diagnostics;
    assert.ok(diagnostics.seekDelayEstimateMs >= 100 && diagnostics.seekDelayEstimateMs <= 300);
    assert.equal(diagnostics.lastEvent.seekDelayMs, latency);
    assert.ok(diagnostics.lastEvent.correctionCount <= 1);
    assert.equal(f.controller.getState().leadMs, 200);
    assert.equal(JSON.parse(f.root.dataset.earMonitorDiagnostics).lastEvent.id, diagnostics.lastEvent.id);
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
  assert.equal(f.audio.muted, true, 'Host recovery immediately begins muted event alignment');
  await f.settle(0);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-8);
  data = structuredClone(data); data.state_revision++; data.player_settings.av_delay.effective_delay_ms = 750; f.setSnapshot(data);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 1e-8);
  data = structuredClone(data); data.state_revision++; data.player_status.anchor.source = 'cast'; f.setSnapshot(data);
  assert.equal(f.audio.paused, true); assert.equal(f.controller.getState().status, 'output_unavailable');
  data = snapshot({ at: f.clock.now(), position: 1, generation: 2 });
  data.state_revision = f.snapshot().state_revision + 1;
  data.current_item = { ...data.current_item, id: 'next', artifact_set_id: 'b' }; data.player_status.item_id = 'next';
  f.setSnapshot(data); await flush(); await f.clock.advance(100);
  assert.equal(f.audio.src, '/api/ear-monitor/audio/next/b/p1');
  await f.settle(0);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .031);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.audio.plays.filter(play => play.src.startsWith('blob:')).length, 1, 'no new unlock across songs');
});

test('interruption requires resume and resume calls play before returning its Promise', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.audio.pause();
  assert.equal(f.controller.getState().status, 'resume_required');
  const before = f.audio.plays.length;
  const pending = f.controller.resume();
  assert.equal(f.audio.plays.length, before + 1);
  assert.equal(f.audio.plays[before].muted, false, 'resume also unlocks synchronously without mute');
  assert.equal(f.audio.muted, true, 'a retained song source is muted in the same click stack');
  await f.settle(200); await pending; await f.settle(200);
  assert.notEqual(f.controller.getState().status, 'resume_required');
  f.audio.blocked = true; f.audio.pause(); await f.controller.resume();
  assert.equal(f.controller.getState().status, 'resume_required');
});

test('gesture activation at a paused Host plays only silent PCM and then restores a muted pause', async t => {
  const f = fixture({ initial: snapshot({ paused: true, intent: false }) }); t.after(() => f.controller.destroy());
  const pending = f.controller.setEnabled(true);
  const play = f.audio.plays[0];
  assert.equal(play.muted, false);
  const blob = f.urls.live.get(play.src);
  assert.equal(blob.type, 'audio/wav');
  const wav = Buffer.from(await blob.arrayBuffer());
  assert.equal(wav.toString('ascii', 0, 4), 'RIFF');
  assert.equal(wav.readUInt16LE(34), 8);
  assert.ok(wav.subarray(44).length > 0 && wav.subarray(44).every(sample => sample === 128), 'unsigned PCM samples are silent');
  await pending;
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
  assert.equal(f.audio.plays.length, 1, 'the paused song is never audibly started');
  assert.deepEqual(f.urls.revoked, [play.src], 'successful unlock releases its silent source even while Host is paused');
});

test('a blocked unlock reuses one blob through resume attempts and destroy releases it once', async () => {
  const f = fixture(); f.audio.blocked = true;
  await f.controller.setEnabled(true); await f.controller.resume();
  assert.equal(f.controller.getState().status, 'resume_required');
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true, 'failed unlock leaves no playing source');
  assert.equal(f.urls.created.length, 1); assert.equal(f.urls.live.size, 1);
  assert.equal(f.urls.revoked.length, 0);
  f.controller.destroy();
  assert.deepEqual(f.urls.revoked, f.urls.created); assert.equal(f.urls.live.size, 0);
  f.controller.destroy(); assert.equal(f.urls.revoked.length, 1, 'cleanup is idempotent');
});

test('initial unlock metadata before play resolves cannot pause the unsynchronized source', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  const clockCallsAtMetadata = [];
  f.audio.addEventListener('loadedmetadata', () => {
    if (f.audio.unlockPending) clockCallsAtMetadata.push(f.calls.filter(call => call.url.includes('/clock')).length);
  });
  const pending = f.controller.setEnabled(true);
  assert.equal(f.audio.plays.length, 1, 'unlock still begins inside the click stack');
  await pending; await f.settle(200);
  assert.deepEqual(clockCallsAtMetadata, [0], 'target is not synchronized when unlock metadata arrives');
  assert.deepEqual(f.audio.unlockEvents, ['play', 'loadedmetadata', 'resolved']);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.controller.getState().tracks.length, 2);
  assert.equal(f.urls.live.size, 0);
});

test('resume metadata before play resolves completes one click after an earlier failed unlock', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  f.audio.blocked = true; await f.controller.setEnabled(true);
  assert.equal(f.controller.getState().status, 'resume_required');
  f.audio.blocked = false;
  const clockCallsAtMetadata = [];
  f.audio.addEventListener('loadedmetadata', () => {
    if (f.audio.unlockPending) clockCallsAtMetadata.push(f.calls.filter(call => call.url.includes('/clock')).length);
  });
  const plays = f.audio.plays.length, pending = f.controller.resume();
  assert.equal(f.audio.plays.length, plays + 1, 'resume also begins synchronously');
  await pending; await f.settle(200);
  assert.deepEqual(clockCallsAtMetadata, [0]);
  assert.deepEqual(f.audio.unlockEvents, ['play', 'loadedmetadata', 'resolved']);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.controller.getState().tracks.length, 2);
  assert.equal(f.urls.created.length, 1, 'resume reuses the failed attempt URL');
  assert.deepEqual(f.urls.revoked, f.urls.created);
});

test('a missing target after successful activation still immediately stops Remote playback', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const data = structuredClone(f.snapshot()); data.state_revision++; data.player_status = null;
  f.setSnapshot(data);
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
  assert.equal(f.controller.getState().status, 'aligning');
});

test('destroy during pending gesture unlock releases the blob and cannot restart playback', async () => {
  const f = fixture(), pending = f.controller.setEnabled(true);
  f.controller.destroy();
  assert.equal(f.urls.live.size, 0); assert.deepEqual(f.urls.revoked, f.urls.created);
  await pending;
  assert.equal(f.audio.paused, true); assert.equal(f.audio.src, '');
  assert.equal(f.calls.length, 0); assert.equal(f.clock.timers.size, 0);
  assert.equal(f.urls.revoked.length, 1);
});

test('native Host media CSP admits blob unlocks and Remote scripts never use inline audio/video sources', async () => {
  const host = readFileSync(new URL('../rust-runtime/src/native_host/files.rs', import.meta.url), 'utf8');
  const directive = host.match(/media-src\s+([^;]+);/)[1].trim();
  assert.equal(directive, "'self' blob:");
  const html = readFileSync(new URL('../static/remote.html', import.meta.url), 'utf8');
  const scripts = new Set([...html.matchAll(/<script\b[^>]*\bsrc="\/([^"/]+\.js)"/g)].map(match => match[1]));
  assert.ok(scripts.has('remote-ear-monitor.js'));
  for (const name of scripts) {
    assert.doesNotMatch(readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8'), /data:(?:audio|video)\//i, name);
  }
  const audio = new SimulatedAudio(new SimulatedTime(), 200); audio.src = 'data:audio/wav;base64,AA==';
  await assert.rejects(audio.play(), /media-src 'self' blob:/, 'inline media is not a usable unlock source under the Host policy');
});

test('a closed library drops old track names immediately without changing the selected ear audio', async t => {
  const initial = snapshot();
  initial.current_item.media_source = {provider:'local'};
  const f = fixture({initial}); t.after(() => f.controller.destroy());
  const item = f.tracksFor(initial.current_item);
  item.tracks.forEach((track, i) => { track.page = i + 1; });
  f.setCatalog({items:[item]});
  await f.start();
  f.controller.selectTrack('p2');
  await f.settle();
  assert.equal(f.controller.getState().tracks[1].label, 'Instrumental');
  const url = f.audio.src;
  const limited = snapshot();
  limited.state_revision = 2;
  limited.played_export_preview = {count:0, titles:[]};
  f.setCatalog({items:[{...item, tracks:item.tracks.map(track => ({...track, label:String(track.page)}))}]});
  f.setSnapshot(limited);
  assert.equal(f.controller.getState().tracks[1].label, '2');
  await f.settle();
  assert.equal(f.audio.src, url);
  assert.equal(f.controller.getState().selectedTrackId, 'p2');
  f.setCatalog({items:[item]});
  f.setSnapshot({...initial, state_revision:3});
  await f.settle();
  assert.equal(f.controller.getState().tracks[1].label, 'Instrumental');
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

for (const change of ['on/off vocal', 'part']) {
  for (const manual of [false, true]) {
    test(`Host ${change} changes keep the ${manual ? 'manually selected' : 'initial default'} Remote track and still align once [D2]`, async t => {
      const f = fixture(); t.after(() => f.controller.destroy());
      const item = f.tracksFor(f.snapshot().current_item);
      item.tracks.forEach(track => { track.page = 1; });
      item.tracks.push({ ...item.tracks[0], id: 'p3', label: 'P2 Original', page: 2,
        url: item.tracks[0].url.replace('/p1', '/p3') });
      f.setCatalog({ items: [item] }); await f.start();
      assert.equal(f.controller.getState().selectedTrackId, 'p1', 'initial default still follows the initial Host choice');
      if (manual) { f.controller.selectTrack('p2'); await f.settle(); }
      const selected = manual ? 'p2' : 'p1';
      for (const [index, hostTrack] of [change === 'part' ? 'p3' : 'p2', 'p1'].entries()) {
        const events = f.controller.getState().diagnostics.events.length;
        const next = snapshot({ at: f.clock.now(), position: 40 + index * 20, generation: 2 + index });
        next.state_revision = f.snapshot().state_revision + 1;
        next.current_item.selected_audio_variant_id = hostTrack;
        next.current_item.selected_pages = [change === 'part' && index === 0 ? 2 : 1];
        item.host_selected_variant_id = hostTrack;
        f.setSnapshot(next); await f.settle();
        const model = f.controller.getState();
        assert.equal(model.selectedTrackId, selected, `Host ${hostTrack} cannot replace the Remote choice`);
        assert.equal(f.audio.src, item.tracks.find(track => track.id === selected).url);
        const request = f.calls.filter(call => call.url.includes('/tracks')).at(-1);
        assert.equal(new URL(request.url, 'http://host.test').searchParams.get('want'), selected,
          'on-demand preparation follows the Remote choice, including an automatic initial default');
        assert.equal(model.diagnostics.events.length, events + 1, 'a new Host playback generation still aligns once');
        assert.equal(model.diagnostics.events.at(-1).reason, 'program');
        assert.ok(Math.abs(measuredErrorMs(f)) <= 15);
        const seeks = f.audio.seeks.length;
        await f.clock.advance(10000);
        assert.equal(f.audio.seeks.length, seeks, 'ordinary playback never adds periodic seeks');
        assert.ok(f.audio.rateWrites.every(rate => rate === 1));
      }
    });
  }
}

for (const manual of [false, true]) {
  test(`a genuinely new song retains the existing ${manual ? 'saved preference' : 'Host default'} selection policy [D2]`, async t => {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    if (manual) { f.controller.selectTrack('p2'); await f.settle(); }
    const next = snapshot({ at: f.clock.now(), position: 1, generation: 2 });
    next.state_revision = f.snapshot().state_revision + 1;
    next.current_item.id = 'next'; next.current_item.artifact_set_id = 'b'; next.player_status.item_id = 'next';
    const item = f.tracksFor(next.current_item); item.host_selected_variant_id = manual ? 'p1' : 'p2';
    f.setCatalog({ items: [item] }); f.setSnapshot(next); await f.settle();
    assert.equal(f.controller.getState().selectedTrackId, 'p2');
    assert.equal(f.audio.src, '/api/ear-monitor/audio/next/b/p2');
    const request = f.calls.filter(call => call.url.includes('/tracks')).at(-1);
    assert.equal(new URL(request.url, 'http://host.test').searchParams.get('want'), manual ? 'p2' : null,
      'a default choice from the previous song does not become a saved preference');
  });
}

for (const reset of ['user selection', 'new song']) {
  test(`an unavailable Remote selection reports its fallback until ${reset} [D2]`, async t => {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    f.controller.selectTrack('p2'); await f.settle();
    const item = f.tracksFor(f.snapshot().current_item); item.tracks = item.tracks.filter(track => track.id === 'p1');
    f.setCatalog({ items: [item] });
    const next = snapshot({ at: f.clock.now(), position: 30, generation: 2 }); next.state_revision++;
    f.setSnapshot(next); await f.settle();
    let model = f.controller.getState();
    assert.equal(model.selectedTrackId, 'p1');
    assert.equal(model.selectionFallback, true, 'fallback is surfaced separately from original-file/transcoding fallback');
    item.tracks = f.tracksFor(next.current_item).tracks;
    const restored = snapshot({ at: f.clock.now(), position: 50, generation: 3 }); restored.state_revision = 3;
    f.setSnapshot(restored); await f.settle();
    model = f.controller.getState();
    assert.equal(model.selectedTrackId, 'p1', 'a Host change cannot automatically switch back either');
    assert.equal(model.selectionFallback, true);
    if (reset === 'user selection') f.controller.selectTrack('p2');
    else {
      const song = snapshot({ at: f.clock.now(), position: 1, generation: 4 }); song.state_revision = 4;
      song.current_item.id = 'next'; song.current_item.artifact_set_id = 'b'; song.player_status.item_id = 'next';
      f.setCatalog({ items: [f.tracksFor(song.current_item)] }); f.setSnapshot(song);
    }
    await f.settle();
    assert.equal(f.controller.getState().selectionFallback, false, `${reset} clears the old fallback notice`);
  });
}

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

const visibility = (f, hidden) => {
  f.root.ownerDocument.hidden = hidden;
  f.root.ownerDocument.dispatchEvent(new Event('visibilitychange'));
};
const backgroundSong = (f, paused = false) => {
  const data = snapshot({at: f.clock.now(), position: 0, generation: 2, paused, intent: true, phase: paused ? 'ready-paused' : 'playing'});
  data.state_revision = f.snapshot().state_revision + 1;
  data.current_item.id = 'next'; data.current_item.artifact_set_id = 'b'; data.player_status.item_id = 'next';
  data.player_status.anchor.transition_hold = paused;
  return data;
};

test('Android service stays active while a new song starts with the screen locked', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), {postMessage: signal => signals.push(signal)});
  const f = fixture({playbackBridge: bridge, pacedClock: true});
  t.after(() => f.controller.destroy());
  const activation = f.controller.setEnabled(true);
  await f.clock.advance(2000); await activation; await f.settle();
  assert.equal(signals.at(-1), 'playing');
  const locked = signals.length;
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  delayedClock(f, () => ({rtt: 2}));
  f.setSnapshot(backgroundSong(f, true)); await f.clock.advance(3000);
  assert.equal(f.audio.paused, true);
  assert.equal(signals.at(-1), 'waiting');
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  assert.equal(f.audio.src, '/api/ear-monitor/audio/next/b/p1');
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
  assert.deepEqual(signals.slice(locked), ['waiting', 'playing'], 'same native ticket throughout the track change');
});

test('switching on while disconnected asks for a press after reconnecting instead of aligning forever', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  f.controller.setConnected(false);
  await f.controller.setEnabled(true); await f.clock.advance(1000);
  assert.equal(f.models.at(-1).status, 'disconnected');
  f.controller.setConnected(true); await f.clock.advance(5000);
  assert.equal(f.models.at(-1).status, 'resume_required');
  await f.controller.resume(); await f.settle();
  assert.equal(f.audio.paused, false);
  assert.equal(f.models.at(-1).status, 'aligned');
});

test('a connection lost while the press is still unlocking the sound asks for another press', async t => {
  for (const lose of [f => { f.controller.setConnected(false); f.controller.setConnected(true); },
    f => f.setSnapshot({ ...snapshot(), state_epoch: 'host-b' })]) {
    const f = fixture(); t.after(() => f.controller.destroy());
    const play = f.audio.play; f.audio.play = () => new Promise(() => {});
    const pending = f.controller.setEnabled(true); await flush();
    lose(f); await pending; await f.clock.advance(5000);
    assert.equal(f.models.at(-1).status, 'resume_required');
    f.audio.play = play; await f.controller.resume(); await f.settle();
    assert.equal(f.models.at(-1).status, 'aligned');
  }
});

test('Android honors the hidden connection grace, then releases its service at expiry', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), {postMessage: signal => signals.push(signal)});
  const f = fixture({playbackBridge: bridge});
  t.after(() => f.controller.destroy()); await f.start();
  assert.equal(signals.at(-1), 'playing');
  const locked = signals.length;
  visibility(f, true); f.controller.setConnected(false); await f.clock.advance(20000);
  assert.equal(f.audio.paused, false);
  f.controller.setConnected(true);
  assert.deepEqual(signals.slice(locked), []);
  f.controller.setConnected(false); await f.clock.advance(30001);
  assert.equal(f.audio.paused, true);
  assert.equal(signals.at(-1), 'off');
});

test('Android transient focus gain realigns while locked without a foreground event', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), {postMessage: signal => signals.push(signal)});
  const f = fixture({playbackBridge: bridge});
  t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  f.audio.pause();
  assert.equal(signals.at(-1), 'paused');
  delayedClock(f, () => ({rtt: 2}));
  const gain = f.audio.play(); // Chromium resumes the element after AUDIOFOCUS_GAIN.
  await f.clock.advance(2000); await gain;
  assert.equal(signals.at(-1), 'playing');
  assert.equal(f.audio.muted, false);
  assert.ok(Math.abs(f.audio.currentTime - f.expected()) < 0.1);
});

test('Android retries a denied background song on visibility and retires the native session on pagehide', async t => {
  const signals = [];
  const bridge = Object.assign(new EventTarget(), {postMessage: signal => signals.push(signal)});
  const f = fixture({playbackBridge: bridge});
  t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); f.audio.blocked = true;
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  assert.equal(f.controller.getState().backgroundBlocked, true);
  assert.equal(signals.at(-1), 'paused');
  f.audio.blocked = false; f.freezeAppTimers(false); visibility(f, false);
  await f.clock.advance(2000); await f.settle();
  assert.equal(signals.at(-1), 'playing');
  const view = f.root.ownerDocument.defaultView;
  view.dispatchEvent(new Event('pagehide'));
  assert.equal(signals.at(-1), 'off');
});

test('hidden song start samples without timer gaps and releases output using native events [background]', async t => {
  const f = fixture({pacedClock: true}); t.after(() => f.controller.destroy());
  const activation = f.controller.setEnabled(true); await f.clock.advance(2000); await activation; await f.settle();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  const calls = clockCalls(f); delayedClock(f, () => ({rtt: 2}));
  f.setSnapshot(backgroundSong(f, true)); await f.clock.advance(3000);
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true, 'Host transition hold is still silent');
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(800);
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false, 'frozen application timers cannot leave output ducked');
  assert.equal(f.audio.src, '/api/ear-monitor/audio/next/b/p1');
  assert.equal(clockCalls(f) - calls, 5, 'one discarded wake exchange and four contiguous probes');
  assert.equal(f.controller.getState().diagnostics.clock.active.samples, 4);
  const seeks = f.audio.seeks.length; await f.clock.advance(15000);
  assert.equal(f.audio.seeks.length, seeks); assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('hidden resume falls back to an old qualified clock, then foreground corrects once [background]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  f.setResponder(url => url.includes('/clock') ? Promise.reject(new TypeError('offline')) : undefined);
  const paused = snapshot({at: f.clock.now(), position: 20, paused: true, intent: false}); paused.state_revision = 2;
  f.setSnapshot(paused); await f.clock.advance(5000);
  const resumed = snapshot({at: f.clock.now(), position: 20}); resumed.state_revision = 3;
  const calls = clockCalls(f); f.setSnapshot(resumed); await f.clock.advance(1000);
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
  assert.equal(f.controller.getState().diagnostics.lastBackgroundClockStart.reason, 'stale_clock');
  await f.clock.advance(20000);
  assert.equal(clockCalls(f) - calls, 1, 'failure does not restart periodic background sampling');
  delayedClock(f, () => ({rtt: 2, offset: 100}));
  f.freezeAppTimers(false); visibility(f, false); await f.clock.advance(1500); await f.settle();
  let events = f.controller.getState().diagnostics.events.filter(event => event.reason === 'foreground');
  assert.equal(events.length, 1); assert.ok(events[0].correctionCount <= 1);
  assert.equal(f.controller.getState().diagnostics.clock.active.offsetMs, 100);
  const seeks = f.audio.seeks.length; await f.clock.advance(15000);
  events = f.controller.getState().diagnostics.events.filter(event => event.reason === 'foreground');
  assert.equal(events.length, 1); assert.equal(f.audio.seeks.length, seeks);
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('a hung hidden clock request cannot hold playback; a late reply stays an event candidate [background]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  let release;
  f.setResponder(url => {
    if (!url.includes('/clock')) return;
    return new Promise(resolve => { release = () => resolve({ok: true, status: 200,
      json: async () => ({ok: true, data: {host_mono_ms: f.clock.now(), clock_epoch: 'clock-a'}})}); });
  });
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  assert.equal(typeof release, 'function');
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
  const seeks = f.audio.seeks.length, applied = f.controller.getState().diagnostics.clock.applications;
  delayedClock(f, () => ({rtt: 2, offset: 100})); release(); await f.clock.advance(1000);
  const state = f.controller.getState();
  assert.equal(f.audio.seeks.length, seeks, 'a late clock reply never causes a running seek');
  assert.equal(state.diagnostics.clock.applications, applied);
  assert.equal(state.diagnostics.clock.pending.offsetMs, 100);
  assert.equal(state.diagnostics.clock.active.offsetMs, 0);
  assert.ok(state.diagnostics.events.filter(event => event.background).every(event => event.correctionCount <= 1));
});

test('hidden clock fallback cannot cross a Host epoch or override permission denial [background]', async t => {
  for (const denied of [false, true]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
    f.setResponder(url => {
      if (!url.includes('/clock')) return;
      if (!denied) return Promise.reject(new TypeError('offline'));
      return {ok: false, status: 403, json: async () => ({ok: false, code: 'ear_monitor_disabled'})};
    });
    const next = backgroundSong(f); if (!denied) next.state_epoch = 'new-host';
    f.setSnapshot(next); await f.clock.advance(1000);
    assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
    if (denied) assert.equal(f.controller.getState().status, 'unavailable', 'permission denial stops an optimistic old-clock start');
    else assert.equal(f.controller.getState().diagnostics.lastBackgroundClockStart, undefined, 'a new Host cannot reuse the previous clock');
  }
});

test('old hidden clocks expire after five minutes without extending their age on reuse [background-clock-safety]', async t => {
  for (const ageMs of [300000, 300001]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    visibility(f, true); f.freezeAppTimers();
    const sampledAt = f.controller.getState().diagnostics.clock.active.sampledAt;
    await f.clock.advance(ageMs - (f.clock.now() - sampledAt));
    f.setResponder(url => url.includes('/clock') ? Promise.reject(new TypeError('offline')) : undefined);
    f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
    assert.equal(!f.audio.paused && !f.audio.muted, ageMs === 300000, `clock age ${ageMs}`);
    assert.equal(f.controller.getState().diagnostics.clock.active.sampledAt, sampledAt, 'reuse never renews the sampling timestamp');
    if (ageMs > 300000) {
      assert.equal(f.controller.getState().status, 'aligning');
      assert.equal(f.controller.getState().diagnostics.lastBackgroundClockStart, undefined);
    }
    assert.ok(f.audio.rateWrites.every(rate => rate === 1));
  }
});

test('only a forward sleep gap above five seconds invalidates hidden starts with young or old clocks [background-clock-safety]', async t => {
  for (const ageMs of [2000, 65000]) for (const jumpMs of [5001, 60000]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    visibility(f, true); f.freezeAppTimers(); await f.clock.advance(ageMs);
    f.jumpWall(jumpMs);
    f.setResponder(url => url.includes('/clock') ? Promise.reject(new TypeError('offline')) : undefined);
    f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
    assert.equal(f.audio.paused, true, `monotonic elapsed ${ageMs}, wall jump ${jumpMs}`);
    assert.equal(f.audio.muted, true); assert.equal(f.controller.getState().status, 'aligning');
    assert.equal(f.controller.getState().diagnostics.lastBackgroundClockStart, undefined);
  }
});

test('hidden fallback tolerates up to five seconds of forward stepping and ignores backward steps [background-clock-safety]', async t => {
  for (const jumpMs of [4999, 5000, -1001, -60000]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000); f.jumpWall(jumpMs);
    f.setResponder(url => url.includes('/clock') ? Promise.reject(new TypeError('offline')) : undefined);
    f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
    assert.equal(f.audio.paused, false, `wall step ${jumpMs}`); assert.equal(f.audio.muted, false);
  }
});

test('foreground resume ignores wall steps, applies the existing candidate and never forces a new round [background-clock-safety]', async t => {
  for (const jumpMs of [1500, 3000, 60000, -1500, -3000, -60000]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    const paused = snapshot({at: f.clock.now(), position: 20, paused: true, intent: false}); paused.state_revision = 2;
    f.setSnapshot(paused); await f.clock.advance(45000);
    assert.ok(f.controller.getState().diagnostics.clock.pending, 'a pre-step lifecycle candidate exists');
    const calls = clockCalls(f), applications = f.controller.getState().diagnostics.clock.applications, plays = f.audio.plays.length;
    f.jumpWall(jumpMs);
    const resumed = snapshot({at: f.clock.now(), position: 20}); resumed.state_revision = 3; f.setSnapshot(resumed);
    assert.equal(f.audio.plays.length, plays + 1, `resume requests play immediately despite wall step ${jumpMs}`);
    assert.equal(f.controller.getState().diagnostics.clock.applications, applications + 1);
    await f.settle();
    assert.equal(clockCalls(f), calls, 'foreground wall steps do not force re-sampling');
    assert.equal(f.audio.muted, false); assert.ok(f.audio.rateWrites.every(rate => rate === 1));
  }
});

test('a wall step during a foreground clock round cannot reject calibration [background-clock-safety]', async t => {
  const f = fixture({pacedClock: true}); t.after(() => f.controller.destroy());
  delayedClock(f, i => { if (i === 2) f.jumpWall(60000); return {rtt: 2}; });
  const activation = f.controller.setEnabled(true); await f.clock.advance(2000); await activation; await f.settle();
  assert.equal(f.controller.getState().diagnostics.lastClockAttempt.result, 'qualified');
  assert.equal(f.controller.getState().diagnostics.clock.active.offsetMs, 0);
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
});

test('foreground event positioning ignores a wall step instead of stopping for a new clock [background-clock-safety]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start(); f.jumpWall(60000);
  const calls = clockCalls(f), seeks = f.audio.seeks.length;
  f.controller.setLeadMs(450);
  assert.equal(f.audio.seeks.length, seeks + 1, 'the manual event positions immediately');
  assert.equal(f.audio.paused, false); await f.settle();
  assert.equal(clockCalls(f), calls); assert.equal(f.audio.muted, false);
});

test('a fresh A1 round recovers after sleep without starting on the old mapping [background-clock-safety]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(2000); f.jumpWall(60000);
  delayedClock(f, () => ({rtt: 2, offset: 60000}));
  const next = backgroundSong(f); next.player_status.anchor.host_mono_ms += 60000;
  const calls = clockCalls(f); f.setSnapshot(next); await f.clock.advance(5);
  assert.equal(f.audio.paused, true, 'no old-clock playback before the new clock qualifies');
  await f.clock.advance(1000);
  assert.equal(clockCalls(f) - calls, 5); assert.equal(f.controller.getState().diagnostics.clock.active.offsetMs, 60000);
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
  assert.equal(f.controller.getState().diagnostics.lastBackgroundClockStart, undefined);
});

test('a pre-sleep pending candidate cannot renew an unsafe clock by being applied later [background-clock-safety]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  delayedClock(f, () => ({rtt: 2})); f.setSnapshot(backgroundSong(f, true)); await f.clock.advance(30);
  assert.ok(f.controller.getState().diagnostics.clock.pending);
  const applications = f.controller.getState().diagnostics.clock.applications;
  f.jumpWall(60000);
  f.setResponder(url => url.includes('/clock') ? Promise.reject(new TypeError('offline')) : undefined);
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
  assert.equal(f.controller.getState().diagnostics.clock.applications, applications);
});

test('a sleep during a clock round rejects its samples and stops an optimistic old-clock start [background-clock-safety]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  delayedClock(f, i => { if (i === 1) f.jumpWall(60000); return {rtt: 2}; });
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  assert.equal(f.controller.getState().diagnostics.lastClockAttempt.result, 'clock_discontinuity');
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
  assert.doesNotMatch(JSON.stringify(f.controller.getState().diagnostics), /wallMs/, 'wall timestamps remain internal');
});

test('a running event cannot position from a discontinuous clock and waits for fresh sampling [background-clock-safety]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000); f.jumpWall(60000);
  f.setResponder(url => url.includes('/clock') ? Promise.reject(new TypeError('offline')) : undefined);
  const seeks = f.audio.seeks.length;
  f.controller.setLeadMs(450); await f.clock.advance(1000);
  assert.equal(f.audio.seeks.length, seeks, 'no seek based on the pre-jump mapping');
  assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
  assert.equal(f.controller.getState().leadMs, 450, 'the manual preference is retained');
});

test('hidden SSE disconnect has a nonextendable 30s grace and short reconnect never restarts audio [background]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start(); visibility(f, true);
  const plays = f.audio.plays.length, seeks = f.audio.seeks.length, calls = clockCalls(f);
  f.controller.setConnected(false); await f.clock.advance(20000); f.controller.setConnected(false);
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
  f.controller.setConnected(true); await f.clock.advance(15000);
  assert.equal(f.audio.plays.length, plays); assert.equal(f.audio.seeks.length, seeks); assert.equal(clockCalls(f), calls);
  f.controller.setConnected(false); await f.clock.advance(20000); f.controller.setConnected(false); await f.clock.advance(10001);
  assert.equal(f.audio.paused, true); assert.equal(f.controller.getState().status, 'disconnected');
});

test('a new Host pause or permission removal ends hidden SSE grace immediately [background]', async t => {
  for (const permission of [false, true]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start(); visibility(f, true);
    f.controller.setConnected(false); await f.clock.advance(1000);
    assert.equal(f.audio.paused, false);
    const next = snapshot({at: f.clock.now(), position: 10, paused: true, intent: false}); next.state_revision = 2;
    if (permission) next.capabilities.ear_monitor = false;
    f.setSnapshot(next);
    assert.equal(f.audio.paused, true); assert.equal(f.audio.muted, true);
  }
});

test('hiding during a foreground positioning seek cannot leave verification output ducked [background]', async t => {
  const f = fixture({seekDelay: 200}); t.after(() => f.controller.destroy()); await f.start();
  f.controller.setLeadMs(450);
  assert.equal(f.controller.getState().diagnostics.positioningPending, true);
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(1000);
  assert.equal(f.controller.getState().diagnostics.positioningPending, false);
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false); assert.equal(f.audio.volume, 1);
  const seeks = f.audio.seeks.length; await f.clock.advance(15000);
  assert.equal(f.audio.seeks.length, seeks); assert.ok(f.audio.rateWrites.every(rate => rate === 1));
});

test('background play denial retries synchronously on visibility and retains an actionable notice [background]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); f.audio.blocked = true;
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  assert.equal(f.controller.getState().status, 'resume_required'); assert.equal(f.controller.getState().backgroundBlocked, true);
  f.audio.blocked = false; f.freezeAppTimers(false);
  const plays = f.audio.plays.length; visibility(f, false);
  assert.equal(f.audio.plays.length, plays + 1, 'foreground retry calls play in the visibility handler, without a timer');
  await flush(); await f.settle();
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false); assert.equal(f.controller.getState().backgroundBlocked, true);
  assert.ok(f.calls.every(call => !call.options.method || call.options.method === 'GET'));
});

test('Media Session metadata and controls own only local monitoring and are removed on disable [background]', async t => {
  const handlers = new Map(), mediaSession = {metadata: null, playbackState: 'none', setActionHandler: (name, handler) => handlers.set(name, handler)};
  const initial = snapshot(); initial.current_item.display_title = 'First song';
  const f = fixture({mediaSession, initial}); t.after(() => f.controller.destroy()); await f.start();
  assert.equal(mediaSession.metadata.title, 'First song'); assert.equal(mediaSession.playbackState, 'playing');
  handlers.get('pause')();
  assert.equal(f.audio.paused, true); assert.equal(f.controller.getState().enabled, true);
  const plays = f.audio.plays.length; handlers.get('play')();
  assert.equal(f.audio.plays.length, plays + 1); await flush(); await f.settle();
  assert.equal(f.audio.muted, false);
  const next = backgroundSong(f); next.current_item.display_title = 'Next song'; f.setSnapshot(next); await f.settle();
  assert.equal(mediaSession.metadata.title, 'Next song');
  assert.doesNotMatch(JSON.stringify(f.controller.getState().diagnostics), /First song|Next song/);
  assert.ok(f.calls.every(call => !call.options.method || call.options.method === 'GET'));
  await f.controller.setEnabled(false);
  assert.equal(handlers.get('play'), null); assert.equal(handlers.get('pause'), null);
  assert.equal(mediaSession.metadata, null); assert.equal(mediaSession.playbackState, 'none');
});

test('a pending background play is retried on foreground without waiting for verification timers [background]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const nativePlay = f.audio.play.bind(f.audio);
  f.audio.play = () => {
    if (f.root.ownerDocument.hidden) {
      f.audio.plays.push({at: f.clock.now(), src: f.audio.src, muted: f.audio.muted});
      return new Promise(() => {}); // A browser may defer, rather than reject, background playback.
    }
    return nativePlay();
  };
  visibility(f, true); f.freezeAppTimers(); f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  const plays = f.audio.plays.length;
  f.freezeAppTimers(false); visibility(f, false);
  assert.equal(f.audio.plays.length, plays + 1);
  await flush(); await f.settle(); assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
});

test('foreground replaces a pending Media Session activation and aborts a hung background clock round [background]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
  let aborted = 0;
  f.setResponder((url, options) => {
    if (!url.includes('/clock')) return;
    return new Promise((resolve, reject) => options.signal.addEventListener('abort', () => {
      aborted++; reject(Object.assign(new Error('aborted'), {name: 'AbortError'}));
    }));
  });
  f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  const nativePlay = f.audio.play.bind(f.audio);
  f.audio.play = () => f.root.ownerDocument.hidden ? new Promise(() => {}) : nativePlay();
  void f.controller.resume(); // The lock-screen media button can also be deferred by the browser.
  delayedClock(f, () => ({rtt: 2})); f.freezeAppTimers(false); visibility(f, false);
  assert.equal(aborted, 1, 'foreground does not wait for the throttled request timeout');
  await f.clock.advance(3000); await f.settle();
  assert.equal(f.audio.paused, false); assert.equal(f.audio.muted, false);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.controller.getState().diagnostics.clock.active.rttMs, 2);
});

test('pagehide cancels essential background sampling and ignores a late lock-screen activation [background]', async t => {
  const unhandled = trackUnhandled(t);
  for (const activation of [false, true]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    visibility(f, true); f.freezeAppTimers(); await f.clock.advance(65000);
    let complete, held;
    if (activation) {
      f.audio.play = () => new Promise(resolve => { complete = resolve; });
      void f.controller.resume();
    } else {
      held = heldClock(f); f.setSnapshot(backgroundSong(f)); await f.clock.advance(10);
      assert.equal(held.sent, 1);
    }
    f.root.ownerDocument.defaultView.dispatchEvent(new Event('pagehide'));
    const models = f.models.length, calls = f.calls.length;
    complete?.(); await f.clock.advance(10000); await settleMicrotasks();
    if (held) assert.equal(held.aborted, 1);
    assert.equal(f.calls.length, calls, 'no request from a late result after leaving the page');
    assert.equal(f.models.length, models, 'no model callback after pagehide');
  }
  assert.deepEqual(unhandled, []);
});

test('foreground autoplay denial does not retry in a loop; a manual resume acknowledges the notice [background]', {timeout: 10000}, async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  visibility(f, true); f.audio.blocked = true; f.setSnapshot(backgroundSong(f)); await f.clock.advance(1000);
  visibility(f, false); await f.clock.advance(1000);
  const plays = f.audio.plays.length; await f.clock.advance(15000);
  assert.equal(f.audio.plays.length, plays); assert.equal(f.controller.getState().status, 'resume_required');
  assert.equal(f.controller.getState().backgroundBlocked, true);
  f.audio.blocked = false; const pending = f.controller.resume();
  assert.equal(f.audio.plays.length, plays + 1); await f.clock.advance(f.audio.delay + 2); await pending; await f.settle();
  assert.equal(f.controller.getState().backgroundBlocked, false); assert.equal(f.audio.muted, false);
});

test('unsupported Media Session actions do not prevent playback and destroy drops owned metadata [background]', async t => {
  const unsupported = {setActionHandler() {throw new Error('unsupported');}};
  const f = fixture({mediaSession: unsupported}); t.after(() => f.controller.destroy()); await f.start();
  assert.equal(f.controller.getState().status, 'aligned');
  f.controller.destroy(); assert.equal(unsupported.metadata, null); assert.equal(unsupported.playbackState, 'none');
});

test('SSE reconnect removes old error listeners and calibrates on the new connection', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  const old = f.eventSource; f.eventSource = new EventTarget(); f.controller.update(f.snapshot());
  old.dispatchEvent(new Event('error'));
  assert.notEqual(f.controller.getState().status, 'disconnected');
  f.eventSource.dispatchEvent(new Event('error'));
  assert.equal(f.controller.getState().status, 'disconnected'); assert.equal(f.audio.paused, true);
  f.controller.setConnected(true); await flush(); await f.settle(200);
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, 18);
  assert.equal(f.controller.getState().status, 'aligned');
});

for (const at of [0, 1000]) test(`tentative playback from ${at}ms stops at exactly three seconds and repeated anchors cannot extend the deadline`, async t => {
  const f = fixture({ initial: snapshot({ at, paused: true, intent: true }) }); t.after(() => f.controller.destroy()); await f.start();
  await f.clock.advance(at + 300);
  const repeated = structuredClone(f.snapshot()); repeated.state_revision++;
  repeated.player_status.anchor.host_mono_ms = f.clock.now(); f.setSnapshot(repeated);
  await f.clock.advance(at + 3000 - f.clock.now() - 1);
  assert.equal(f.audio.paused, false);
  await f.clock.advance(1);
  assert.equal(f.clock.now(), at + 3000);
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
  f.setSnapshot(restored); await flush(); await f.settle(200);
  assert.equal(f.controller.getState().status, 'aligned');
});

test('a lifecycle clock 403 immediately before Q5 removal cannot poison restored permission', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.setResponder(url => url.includes('/clock') ? { ok: false, status: 403, json: async () => ({ ok: false }) } : null);
  await f.clock.advance(limits.clockFollowupMs);
  assert.equal(f.controller.getState().status, 'unavailable');
  const disabled = structuredClone(f.snapshot()); disabled.state_revision++; disabled.capabilities.ear_monitor = false;
  f.setSnapshot(disabled);
  const requests = f.calls.length; await f.clock.advance(5000);
  assert.equal(f.calls.length, requests);
  f.setResponder(null);
  const enabled = structuredClone(disabled); enabled.state_revision++; enabled.capabilities.ear_monitor = true;
  f.setSnapshot(enabled); await flush(); await f.settle();
  assert.equal(f.controller.getState().status, 'aligned', 'permission restoration must obtain a qualified clock without another gesture');
  assert.equal(f.audio.muted, false);
});

function preparingItem(f, { original = true, retryAfter = 100 } = {}) {
  const item = f.tracksFor(f.snapshot().current_item);
  item.tracks = [{ ...item.tracks[0], state: 'preparing', delivery: 'transcoded', retry_after_ms: retryAfter,
    ...(original ? { original_url: `${item.tracks[0].url}?original=1` } : {}) }];
  return item;
}

test('preparing polls no faster than two seconds then starts transcoded audio on the original element', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  const item = preparingItem(f); f.setCatalog({ items: [item] }); await f.start();
  assert.equal(f.controller.getState().status, 'preparing');
  assert.equal(f.audio.src, '');
  await f.clock.advance(3000 - f.clock.now() - 1);
  assert.equal(f.calls.filter(call => call.url.includes('/tracks')).length, 1);
  item.tracks[0].state = 'ready'; await f.settle(201);
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.controller.getState().tracks[0].delivery, 'transcoded');
  assert.equal(f.audio.plays.filter(call => call.src.startsWith('blob:')).length, 1);
  const requests = f.calls.filter(call => call.url.includes('/tracks'));
  assert.ok(requests.every((call, i) => i === 0 || call.at - requests[i - 1].at >= 2000));
});

test('sixty-second timeout locks Host-provided original_url until explicit reselection', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  const item = preparingItem(f); f.setCatalog({ items: [item] }); await f.start();
  const notifiedTrack = () => {
    const model = f.models.at(-1);
    return model.tracks.find(track => track.id === model.selectedTrackId);
  };
  assert.equal(notifiedTrack().delivery, 'transcoded');
  await f.clock.advance(61000 - f.clock.now());
  assert.equal(f.clock.now(), 61000);
  assert.equal(f.audio.src, item.tracks[0].original_url);
  assert.equal(f.controller.getState().tracks[0].delivery, 'original_fallback');
  assert.equal(item.tracks[0].state, 'preparing', 'the Host has not completed or selected fallback');
  assert.equal(item.tracks[0].delivery, 'transcoded');
  assert.equal(notifiedTrack().delivery, 'original_fallback', 'onChange lets R2 show its latency notice immediately');
  await f.settle(200); assert.equal(f.controller.getState().status, 'aligned');
  const polls = f.calls.filter(call => call.url.includes('/tracks'));
  assert.ok(polls.length <= 31);
  assert.ok(polls.every((call, i) => i === 0 || call.at - polls[i - 1].at >= 2000));
  item.tracks[0].state = 'ready'; item.tracks[0].url += '?aac=1';
  const data = structuredClone(f.snapshot()); data.state_revision++; data.playlist = [{ id: 'head', artifact_set_id: 'b', cache_status: 'pending' }];
  f.setSnapshot(data); await flush();
  assert.equal(f.audio.src, item.tracks[0].original_url, 'later catalog refresh must not switch a fallback song midway');
  assert.equal(notifiedTrack().delivery, 'original_fallback', 'backend readiness cannot hide the active-source notice');
  f.controller.selectTrack('p1'); await flush(); await f.settle(200);
  assert.equal(f.audio.src, item.tracks[0].url);
  assert.equal(f.controller.getState().tracks[0].delivery, 'transcoded');
  assert.equal(notifiedTrack().delivery, 'transcoded', 'explicit reselection clears the fallback notice');
  assert.ok(f.calls.some(call => call.url.includes('/tracks') && new URL(call.url, 'http://test').searchParams.get('want') === 'p1'));
});

test('onChange clears the local original fallback notice when the next song starts', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  f.setCatalog({ items: [preparingItem(f)] }); await f.start(); await f.clock.advance(60000);
  const previous = f.models.at(-1);
  assert.equal(previous.tracks.find(track => track.id === previous.selectedTrackId).delivery, 'original_fallback');
  const next = snapshot({ at: f.clock.now(), position: 0, generation: 2 });
  next.state_revision = f.snapshot().state_revision + 1;
  next.current_item.id = 'next'; next.current_item.artifact_set_id = 'b'; next.player_status.item_id = 'next';
  f.setCatalog({ items: [f.tracksFor(next.current_item)] }); f.setSnapshot(next); await flush(); await f.settle(200);
  const model = f.models.at(-1);
  assert.equal(f.audio.src, '/api/ear-monitor/audio/next/b/p1');
  assert.equal(model.tracks.find(track => track.id === model.selectedTrackId).delivery, 'original');
});

test('missing original_url cannot bypass the bounded preparation deadline', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  f.setCatalog({ items: [preparingItem(f, { original: false })] }); await f.start();
  await f.clock.advance(60000);
  assert.equal(f.controller.getState().status, 'no_tracks'); assert.equal(f.audio.paused, true);
  const requests = f.calls.length; await f.clock.advance(10000); assert.equal(f.calls.length, requests);
});

test('backend original_fallback remains playable even when task state records failed', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  const item = f.tracksFor(f.snapshot().current_item);
  item.tracks[0].state = 'failed'; item.tracks[0].delivery = 'original_fallback';
  f.setCatalog({ items: [item] }); await f.start();
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.controller.getState().tracks[0].delivery, 'original_fallback');
});

test('queue-head prefetch reads only a Range prefix even when the server replies 200', async t => {
  const initial = snapshot(); initial.playlist = [{ id: 'head', artifact_set_id: 'b', cache_status: 'ready' }];
  const f = fixture({ initial }); t.after(() => f.controller.destroy());
  const next = f.tracksFor(initial.playlist[0]); next.role = 'next';
  f.setCatalog({ items: [f.tracksFor(initial.current_item), next] }); await f.start();
  const prefetches = f.calls.filter(call => call.options.headers?.Range);
  assert.equal(prefetches.length, 1); assert.equal(prefetches[0].url, next.tracks[0].url);
  assert.equal(prefetches[0].options.headers.Range, 'bytes=0-65535');
  assert.equal(f.reads.read, 1); assert.equal(f.reads.cancel, 1);
  assert.equal(f.audio.src, '/api/ear-monitor/audio/song/a/p1');
  await f.clock.advance(5000);
  assert.equal(f.calls.filter(call => call.options.headers?.Range).length, 1);
});

test('queue-head preparation polls to readiness without interrupting current playback', async t => {
  const initial = snapshot(); initial.playlist = [{ id: 'head', artifact_set_id: 'b', cache_status: 'ready' }];
  const f = fixture({ initial }); t.after(() => f.controller.destroy());
  const next = f.tracksFor(initial.playlist[0]); next.role = 'next'; next.tracks = [{ ...next.tracks[0], state: 'preparing', delivery: 'transcoded' }];
  f.setCatalog({ items: [f.tracksFor(initial.current_item), next] }); await f.start();
  assert.equal(f.controller.getState().status, 'aligned');
  assert.equal(f.calls.filter(call => call.options.headers?.Range).length, 0);
  next.tracks[0].state = 'ready'; await f.clock.advance(1800);
  assert.equal(f.calls.filter(call => call.options.headers?.Range).length, 1);
  assert.equal(f.audio.paused, false); assert.equal(f.controller.getState().status, 'aligned');
});

test('audio 409 enters preparation rather than rejecting the selected track', async t => {
  for (const code of [2, 4]) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    f.setMediaStatus(409); f.audio.error = { code }; f.audio.dispatchEvent(new Event('error')); await flush();
    assert.equal(f.controller.getState().status, 'preparing'); assert.equal(f.controller.getState().selectedTrackId, 'p1');
    assert.ok(f.calls.some(call => call.options.method === 'HEAD'));
    f.setMediaStatus(200); await f.clock.advance(2000);
    assert.equal(f.controller.getState().status, 'aligned'); assert.equal(f.controller.getState().selectedTrackId, 'p1');
  }
});

test('a failed poll while preparing waits its turn instead of repeating at once', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  f.setCatalog({ items: [preparingItem(f)] }); await f.start();
  f.setResponder(url => url.includes('/tracks') ? Promise.reject(new Error('offline')) : null);
  // Retries without a wait would keep the clock at one moment for good: past the count no timer runs any more.
  let timers = 0; const schedule = f.clock.setTimeout; f.clock.setTimeout = (...args) => ++timers > 200 ? 0 : schedule(...args);
  for (let step = 0; step < 6000 && timers < 200; step += 250) await f.clock.advance(250);
  assert.ok(timers < 100, `${timers} timers in six seconds`);
  f.setResponder(null); f.setCatalog(null); await f.clock.advance(6000); await f.settle();
  assert.equal(f.controller.getState().status, 'aligned');
});

test('a slow answer about the last song never hides that the next one failed', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  let answered = 0;
  f.setResponder((url, options) => options.method !== 'HEAD' ? null : url.includes('/song/') ? new Promise(() => {}) : (answered++, { ok: false, status: 409 }));
  const fail = async () => { f.audio.error = { code: 2 }; f.audio.dispatchEvent(new Event('error')); await flush(); };
  await fail();
  const data = snapshot({ generation: 2, at: f.clock.now() }); data.state_revision = 2;
  data.current_item.id = 'new'; data.current_item.artifact_set_id = 'b'; data.player_status.item_id = 'new';
  f.setSnapshot(data); await f.settle();
  await fail();
  assert.deepEqual([answered, f.controller.getState().status], [1, 'preparing']);
});

test('audio 410 reloads the catalog and repeated stale URLs cannot retry forever', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.setMediaStatus(410); f.audio.error = { code: 2 }; f.audio.dispatchEvent(new Event('error')); await flush(); await f.settle(200);
  assert.equal(f.controller.getState().selectedTrackId, 'p1', 'first stale response refreshes the list');
  f.audio.error = { code: 2 }; f.audio.dispatchEvent(new Event('error')); await flush(); await f.settle(200);
  assert.equal(f.controller.getState().selectedTrackId, 'p2', 'same stale URL is not retried indefinitely');
});

test('a late catalog from the previous generation never replaces the new song', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  let finishOld;
  f.setResponder(url => url.includes('/tracks?item_id=song') ? new Promise(resolve => { finishOld = resolve; }) : null);
  const pending = f.controller.setEnabled(true); await flush();
  const oldRequest = f.calls.find(call => call.url.includes('/tracks'));
  const data = snapshot({ generation: 2 }); data.state_revision = 2;
  data.current_item.id = 'new'; data.current_item.artifact_set_id = 'b'; data.player_status.item_id = 'new';
  f.setSnapshot(data); await flush();
  finishOld({ ok: true, status: 200, json: async () => ({ ok: true, data: { items: [f.tracksFor({ id: 'song', artifact_set_id: 'a' })] } }) });
  await pending; await f.settle(200);
  assert.equal(oldRequest.options.signal.aborted, true);
  assert.equal(f.audio.src, '/api/ear-monitor/audio/new/b/p1');
  assert.ok(f.audio.plays.every(play => !play.src.includes('/song/')));
});

test('existing heartbeats neither recalibrate nor seek or change playback rate [D3]', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  await f.clock.advance(limits.clockFollowupMs + 1000); // Finish the one startup-linked silent sample first.
  const clockCalls = f.calls.filter(call => call.url.includes('/clock')).length;
  const seeks = f.audio.seeks.length, models = f.models.length;
  const heartbeat = value => { const event = new Event('heartbeat'); event.data = JSON.stringify({ host_mono_ms: value }); f.eventSource.dispatchEvent(event); };
  for (let i = 0; i < 4; i++) { heartbeat(f.clock.now() - 1); await f.clock.advance(1000); }
  for (let i = 0; i < 3; i++) {
    heartbeat(f.clock.now() + 30); await flush();
    assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, clockCalls);
    await f.clock.advance(1000);
  }
  f.controller.heartbeat({ host_mono_ms: f.clock.now() + 1000 }); await flush();
  assert.equal(f.calls.filter(call => call.url.includes('/clock')).length, clockCalls);
  assert.equal(f.audio.seeks.length, seeks);
  assert.ok(f.audio.rateWrites.every(rate => rate === 1));
  assert.equal(f.models.length, models, 'heartbeat jitter never flashes an aligning label');
  assert.ok(f.calls.every(call => !call.url.includes('/events')));
});

test('confirmed paused and ready-paused observations remain aligned until Host playback resumes', async t => {
  for (const phase of ['paused', 'ready-paused']) {
    const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
    const stopped = snapshot({ at: f.clock.now(), position: 10.2, paused: true, intent: false, phase }); stopped.state_revision = 2;
    f.setSnapshot(stopped); await f.clock.advance(10000);
    assert.equal(f.audio.paused, true);
    assert.equal(f.controller.getState().status, 'aligned', `${phase} does not become an endless alignment notice`);
    assert.ok(Math.abs(f.audio.currentTime - 10.4) < 1e-9);
    const recovered = snapshot({ at: f.clock.now(), position: 23 }); recovered.state_revision = 3;
    const plays = f.audio.plays.length;
    f.setSnapshot(recovered);
    assert.equal(f.audio.plays.length, plays + 1, 'a playing observation immediately requests muted playback');
    assert.equal(f.audio.muted, true);
    await f.settle(200);
    assert.equal(f.controller.getState().status, 'aligned');
    assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .031);
  }
});

test('starting and ambiguous U13 observations wait without inventing playback, then follow a playing anchor', async t => {
  for (const phase of ['starting', null]) {
    const initial = snapshot({ paused: true, intent: false, phase });
    if (phase === null) delete initial.player_status.observed_phase;
    const f = fixture({ initial }); t.after(() => f.controller.destroy()); await f.start();
    assert.equal(f.audio.paused, true);
    assert.equal(f.controller.getState().status, phase === 'starting' ? 'aligning' : 'aligned');
    await f.clock.advance(2800);
    assert.equal(f.controller.getState().status, 'aligning');
    await f.clock.advance(10000);
    assert.equal(f.audio.currentTime, 10.2, 'false intent never authorizes extrapolated playback');
    const recovered = snapshot({ at: f.clock.now(), position: 23 }); recovered.state_revision = 2;
    const plays = f.audio.plays.length;
    f.setSnapshot(recovered);
    assert.equal(f.audio.plays.length, plays + 1, 'recovery immediately starts muted alignment');
    assert.equal(f.audio.muted, true);
    await f.settle(200);
    assert.equal(f.controller.getState().status, 'aligned');
    assert.ok(Math.abs(f.audio.currentTime - f.expected()) < .031);
    assert.equal(f.audio.plays.filter(play => play.src.startsWith('blob:')).length, 1);
  }
});

test('capability removal while preparing cancels polls and prevents timeout fallback loads', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); f.setCatalog({ items: [preparingItem(f)] }); await f.start();
  const disabled = structuredClone(f.snapshot()); disabled.state_revision++; disabled.capabilities.ear_monitor = false; f.setSnapshot(disabled);
  const requests = f.calls.length; await f.clock.advance(65000);
  assert.equal(f.calls.length, requests); assert.equal(f.audio.src, '');
  assert.equal(f.controller.getState().status, 'unavailable');
});

test('late pause events never consume a later real user interruption', async t => {
  const f = fixture(); t.after(() => f.controller.destroy()); await f.start();
  f.audio.dispatchEvent(new Event('pause'));
  assert.equal(f.controller.getState().status, 'aligned', 'an old event cannot pause currently advancing media');
  f.audio.pause();
  assert.equal(f.controller.getState().status, 'resume_required');
});

test('pending gesture unlock can be stopped before loading tracks and times out to Resume', async t => {
  const f = fixture(); t.after(() => f.controller.destroy());
  let late;
  f.audio.play = () => new Promise(resolve => { late = resolve; });
  f.controller.setLeadMs(370);
  const pending = f.controller.setEnabled(true);
  assert.equal(f.controller.getState().enabled, true);
  await f.controller.setEnabled(false);
  await pending;
  const stale = late;
  const retry = f.controller.setEnabled(true);
  stale(); await flush();
  await f.clock.advance(10050);
  await retry;
  assert.equal(f.controller.getState().status, 'resume_required');
  late(); await flush();
  assert.equal(f.controller.getState().status, 'resume_required');
  assert.equal(f.controller.getState().leadMs, 370);
  await f.controller.setEnabled(false);
  assert.equal(f.controller.getState().status, 'off');
  assert.equal(f.urls.live.size, 0);
});
