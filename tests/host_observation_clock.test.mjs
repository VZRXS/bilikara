import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import test from 'node:test';

const source = readFileSync(new URL('../static/host-observation-clock.js', import.meta.url), 'utf8');
function fixture(samples = []) {
  let time = 1000, calls = 0, nextTimer = 0;
  const timers = new Map(), listeners = new Map(), windowListeners = new Map(), starts = [];
  let aborts = 0;
  class NoAbortController { constructor() {aborts++; throw Error('helper must not create an abort controller');} }
  let permissionCallback, disconnected = false;
  const group = {hidden: false};
  const toggle = {value: 'true', getAttribute: name => name === 'aria-checked' ? toggle.value : null};
  class MutationObserver {
    constructor(callback) { permissionCallback = callback; }
    observe(target, options) { assert.equal(target, toggle); assert.deepEqual(Array.from(options.attributeFilter), ['aria-checked']); }
    disconnect() { disconnected = true; }
  }
  const document = {hidden: false, addEventListener: (name, fn) => listeners.set(name, fn),
    removeEventListener: name => listeners.delete(name), getElementById: name => name === 'ear-monitor-host-toggle' ? toggle : name === 'ear-monitor-host-settings' ? group : null};
  const setTimeout = (fn, ms) => { const id = ++nextTimer; timers.set(id, {fn, ms, due: time + ms}); return id; };
  const clearTimeout = id => timers.delete(id);
  const context = {performance: {now: () => time}, setTimeout, clearTimeout, AbortController: NoAbortController,
    Date: {now() { throw Error('Wall clock must not participate'); }}};
  runInNewContext(source, context);
  const request = async (url, options) => {
    assert.equal(url, '/api/ear-monitor/clock'); assert.equal(options.signal, undefined);
    assert.equal(options.cache, 'no-store');
    starts.push(time);
    const sample = samples[calls++] || {};
    if (sample.reject) throw Error('offline');
    const start = time, rtt = sample.rtt ?? 2;
    time += rtt;
    return {ok: !sample.status, status: sample.status || 200, json: async () => ({ok: true,
      data: {host_mono_ms: start + rtt / 2 + (sample.offset ?? 500), clock_epoch: sample.epoch ?? 'epoch-a'}})};
  };
  const clock = new context.BilikaraHostObservationClock.HostClock({now: () => time, request,
    setTimeout, clearTimeout, AbortController: NoAbortController, document, MutationObserver,
    window: {addEventListener: (name, fn) => windowListeners.set(name, fn), removeEventListener: name => windowListeners.delete(name)}});
  const capture = (read = () => 12, enabled = true) => clock.capture(read, {enabled});
  const sync = async (targetClock = clock) => {
    let finished = false;
    const operation = targetClock.synchronize();
    operation.finally(() => {finished = true;});
    while (!finished) {
      await Promise.resolve();
      if (targetClock.pacing) {
        const id = targetClock.pacing.timer, timer = timers.get(id);
        time = Math.max(time, timer.due); timers.delete(id); timer.fn();
      }
    }
    await operation;
  };
  return {clock, capture, request, sync, timers, listeners, windowListeners, document, context, group, starts,
    get aborts() {return aborts;},
    togglePermission(value) {toggle.value = String(value); permissionCallback();},
    get observerDisconnected() {return disconnected;},
    async advance(ms) {
      const target = time + ms;
      for (;;) {
        const next = [...timers].filter(([, timer]) => timer.due <= target).sort((a, b) => a[1].due - b[1].due)[0];
        if (!next) break;
        time = next[1].due; timers.delete(next[0]); next[1].fn();
        if (clock.inFlight) await sync();
      }
      time = Math.max(time, target);
    },
    get calls() {return calls;}, get time() {return time;}, set time(value) {time = value;}};
}

test('Host clock chooses minimum RTT, freezes the media sample and ignores wall-clock time', async () => {
  const f = fixture([20, 8, 4, 2].map(rtt => ({rtt})));
  assert.equal(f.capture().timing.status, 'uncalibrated');
  await f.sync();
  assert.equal(f.calls, 4); assert.equal(f.clock.best.rtt, 2);
  const before = f.time;
  const sample = f.capture(() => { f.time += 2; return 31.25; });
  assert.equal(sample.value, 31.25);
  assert.equal(sample.timing.status, 'calibrated');
  assert.equal(sample.timing.sampled_host_mono_ms, before + 1 + 500);
  assert.equal(sample.timing.sample_span_ms, 2);
  assert.equal(sample.timing.clock_epoch, 'epoch-a');
  assert.ok(Object.isFrozen(sample.timing));
  f.time += 500;
  assert.equal(sample.timing.sampled_host_mono_ms, before + 501, 'pending sends retain the original sample');
  f.clock.destroy(); assert.equal(f.timers.size, 0);
});

test('a reading interrupted by a pause of the page is taken again', async () => {
  const f = fixture(); f.capture(); await f.sync();
  let reads = 0;
  const sample = f.capture(() => { f.time += ++reads === 1 ? 40 : 1; return reads; });
  assert.deepEqual([reads, sample.value, sample.timing.status, sample.timing.sample_span_ms], [2, 2, 'calibrated', 1]);
  // Three readings at most; a page that is slow every time says so.
  reads = 0;
  assert.equal(f.capture(() => { f.time += 6; reads++; return 1; }).timing.status, 'sampling_gap');
  assert.equal(reads, 3);
  f.clock.destroy(); assert.equal(f.timers.size, 0);
});

test('Host timing rejects coarse samples, backwards time, stale calibration and poor RTT', async () => {
  const f = fixture(); f.capture(); await f.sync();
  assert.equal(f.capture(() => {f.time += 6; return 1;}).timing.status, 'sampling_gap');
  f.time += 30001;
  assert.equal(f.capture().timing.status, 'uncalibrated');
  await f.sync();
  f.time = f.clock.best.at - 100;
  assert.equal(f.capture().timing.status, 'uncalibrated');
  f.clock.destroy();
  const slow = fixture(Array.from({length: 4}, () => ({rtt: 21})));
  slow.capture(); await slow.sync();
  assert.equal(slow.capture().timing.status, 'uncalibrated');
  assert.equal(slow.clock.best, null); slow.clock.destroy();
});

test('new epoch clears prior mappings and a round never mixes process epochs', async () => {
  const f = fixture([{rtt: 1, epoch: 'old'}, ...Array.from({length: 3}, () => ({rtt: 4, epoch: 'new', offset: 900}))]);
  f.capture(); await f.sync();
  assert.equal(f.clock.best.epoch, 'new'); assert.equal(f.clock.best.rtt, 4);
  assert.equal(f.capture().timing.sampled_host_mono_ms, f.time + 900);
  f.clock.destroy();
});

test('calibration reserves two seconds for delivery and promotes a newer mapping before the Host limit', async () => {
  const f = fixture(); f.capture(); await f.sync();
  const original = f.clock.best;
  f.clock.calibrations = [original];
  f.clock.suspended = true; f.clock.cancelWork();
  f.time = original.at + 28000;
  assert.equal(f.capture().timing.status, 'calibrated', '28s capture plus 2s delivery fits the Host 30s budget');
  f.time += 1;
  assert.equal(f.capture().timing.status, 'uncalibrated', 'the page must not claim precision in the reserved delivery margin');
  f.clock.remember([{at: f.time - 1000, rtt: 4, epoch: 'epoch-a', offset: 600}]);
  const sample = f.capture().timing;
  assert.equal(sample.status, 'calibrated');
  assert.equal(sample.calibration_age_ms, 1000);
  assert.equal(sample.sampled_host_mono_ms, f.time + 600, 'an old minimum cannot hide a still-usable recent probe');
  f.clock.destroy();
});

test('an ageing minimum gets a paced four-probe refresh after 20s, before the 28s capture deadline', async () => {
  const f = fixture([...Array.from({length: 4}, () => ({rtt: 1})), ...Array.from({length: 8}, () => ({rtt: 4}))]);
  f.capture(); await f.sync(); const original = f.clock.best;
  await f.advance(23000);
  assert.equal(f.calls, 9, 'one ordinary warm probe followed by an early four-probe refresh');
  assert.ok(f.starts[5] - original.at >= 20000 && f.starts[8] - original.at < 28000);
  assert.ok(f.starts.slice(6).every((at, index) => at - f.starts[index + 5] >= 250));
  assert.equal(f.clock.best, original, 'a slower refresh does not renew or replace the minimum');
  assert.equal(f.capture().timing.status, 'calibrated'); f.clock.destroy();
});

test('a discarded slow warm probe refreshes with multiple samples after 5s even with a young mapping', async () => {
  const f = fixture([...Array.from({length: 4}, () => ({})), {rtt: 134}, ...Array.from({length: 4}, () => ({rtt: 4}))]);
  f.capture(); await f.sync();
  f.time = f.clock.lastAttempt + 15000;
  f.clock.remember([{at: f.time - 1000, rtt: 1, epoch: 'epoch-a', offset: 500}]);
  f.clock.synchronize(true); await f.sync();
  assert.equal(f.calls, 5); assert.equal(f.clock.best.rtt, 1);
  await f.advance(6000);
  assert.equal(f.calls, 9, 'bad RTT schedules a multi-probe retry rather than another 15s single probe');
  assert.ok(f.starts[5] - f.starts[4] >= 5000 && f.starts[5] - f.starts[4] <= 5200);
  assert.ok(f.clock.calibrations.every(sample => sample.rtt <= 20));
  assert.equal(f.capture().timing.status, 'calibrated'); f.clock.destroy();
});

test('permission off stops probes and a later enable can recover from 403', async () => {
  const f = fixture([{status: 403}]);
  assert.equal(f.capture(() => 1, false).timing.status, 'disabled'); assert.equal(f.calls, 0);
  f.capture(); await f.sync();
  assert.equal(f.calls, 1); assert.equal(f.clock.blocked, true);
  f.time += 1000; f.capture(); await f.sync(); assert.equal(f.calls, 1);
  f.time += 5000; f.capture(); await f.sync();
  assert.equal(f.calls, 5); assert.equal(f.capture().timing.status, 'calibrated');
  f.capture(() => 1, false); assert.equal(f.calls, 5);
  f.capture(); await f.sync(); assert.equal(f.calls, 9);
  f.clock.destroy();
});

test('Host background keeps valid samples; resume invalidates mapping and destroy removes handlers', async () => {
  const f = fixture(); f.capture(); await f.sync();
  f.document.hidden = true; f.listeners.get('visibilitychange')();
  assert.equal(f.capture().timing.status, 'calibrated', 'minimizing Host must not stop Remote ear monitoring');
  f.document.hidden = false; f.listeners.get('visibilitychange')(); await f.sync();
  assert.equal(f.capture().timing.status, 'calibrated');
  f.clock.destroy(); assert.equal(f.listeners.size, 0); assert.equal(f.timers.size, 0);
  assert.equal(f.windowListeners.size, 0, 'pageshow, pagehide and focus handlers are removed');
});

test('pagehide stops new Host clock probes until pageshow, without aborting a request (CI-10d)', async () => {
  const f = fixture(); f.capture(); await f.sync();
  const probes = f.starts.length;
  assert.ok(f.timers.size > 0, 'a warm probe is scheduled while the page is shown');
  f.windowListeners.get('pagehide')();
  assert.equal(f.timers.size, 0, 'leaving the page cancels the scheduled warm probe');
  await f.clock.synchronize();
  await f.advance(120000);
  assert.equal(f.starts.length, probes, 'no probe starts after pagehide');
  assert.equal(f.aborts, 0, 'no request is ever aborted');
  f.windowListeners.get('pageshow')(); await f.sync();
  assert.ok(f.starts.length > probes, 'pageshow resumes probing');
  assert.equal(f.capture().timing.status, 'calibrated');
});

test('timeout discards the late result without aborting or freeing its outstanding request slot', async () => {
  const f = fixture(); let resolve, calls = 0;
  f.clock.request = (_url, options) => {
    assert.equal(options.signal, undefined); calls++;
    return new Promise(done => {resolve = done;});
  };
  f.capture(); const old = f.clock.inFlight;
  const timeout = [...f.timers.values()].find(timer => timer.ms === 1000); assert.ok(timeout);
  f.time += 1001; timeout.fn();
  f.capture(); assert.equal(f.clock.synchronize(), old); assert.equal(calls, 1);
  resolve({ok: true, status: 200, json: async () => ({ok: true,
    data: {clock_epoch: 'epoch-a', host_mono_ms: f.time + 500}})});
  await old;
  assert.equal(f.clock.best, null); assert.equal(f.aborts, 0);
  f.clock.destroy(); assert.equal(f.timers.size, 0);
});

test('focus, visibility and permission invalidation discard replies without abort or request overlap', async () => {
  const f = fixture(); let resolve, calls = 0;
  f.clock.request = (_url, options) => {
    assert.equal(options.signal, undefined); calls++;
    return new Promise(done => {resolve = done;});
  };
  f.capture(); const old = f.clock.inFlight;
  f.listeners.get('visibilitychange')(); f.clock.onResume();
  f.togglePermission(false); f.togglePermission(true);
  assert.equal(f.clock.synchronize(), old); assert.equal(calls, 1);
  f.document.hidden = true; f.listeners.get('visibilitychange')();
  resolve({ok: false, status: 403}); await old;
  assert.equal(f.clock.blocked, false, 'obsolete permission replies do not own the new epoch');
  assert.equal(f.clock.best, null); assert.equal(f.aborts, 0);
  f.clock.request = f.request;
  await f.advance(20001);
  assert.equal(f.calls, 1); assert.equal(f.capture().timing.status, 'calibrated');
  f.clock.destroy();
});

test('probe starts remain spaced below the server budget across cold rounds and lifecycle resets', async () => {
  const f = fixture();
  for (let round = 0; round < 3; round++) {
    f.clock.invalidate(); f.capture(); await f.sync();
    assert.equal(f.calls, (round + 1) * 4);
  }
  for (let i = 1; i < f.starts.length; i++) assert.ok(f.starts[i] - f.starts[i - 1] >= 250);
  for (const start of f.starts) assert.ok(f.starts.filter(at => at >= start && at - start < 1000).length <= 4);
  assert.equal(f.aborts, 0); f.clock.destroy();
});

test('the first qualified paced reply is usable before the rest of the cold round finishes', async () => {
  const f = fixture(); f.capture();
  for (let i = 0; i < 8; i++) await Promise.resolve();
  assert.equal(f.calls, 1); assert.ok(f.clock.pacing);
  assert.equal(f.capture().timing.status, 'calibrated');
  await f.sync(); assert.equal(f.calls, 4); f.clock.destroy();
});

test('429 cooldown survives focus and permission changes and grows without a retry storm', async () => {
  const f = fixture([{status: 429}, {status: 429}]);
  f.capture(); await f.sync(); assert.equal(f.calls, 1);
  const first = f.clock.retryAt; assert.equal(first - f.time, 5000);
  f.clock.onResume(); f.togglePermission(false); f.togglePermission(true);
  await f.sync(); assert.equal(f.calls, 1);
  f.time = first - 1; f.capture(); await f.sync(); assert.equal(f.calls, 1);
  f.time = first; f.capture(); await f.sync(); assert.equal(f.calls, 2);
  const second = f.clock.retryAt; assert.equal(second - f.time, 10000);
  for (let i = 0; i < 20; i++) {f.clock.onResume(); f.capture(); await f.sync();}
  assert.equal(f.calls, 2);
  f.time = second; f.capture(); await f.sync(); assert.equal(f.calls, 6);
  assert.equal(f.clock.best.epoch, 'epoch-a');
  assert.equal(f.clock.backoffMs, 5000); f.clock.destroy();
});

test('a focus event during 429 cooldown still permits an automatic bounded warm recovery', async () => {
  const f = fixture([{status: 429}]); f.capture(); await f.sync();
  f.clock.onResume(); await f.sync();
  assert.equal(f.calls, 1); assert.notEqual(f.clock.timer, null);
  await f.advance(15001);
  assert.equal(f.calls, 2, 'recovery is one warm probe without a new media capture');
  assert.equal(f.clock.best.epoch, 'epoch-a'); f.clock.destroy();
});

test('a temporary failed warm probe retains a fresh mapping and schedules its next visible probe', async () => {
  const f = fixture([...Array.from({length: 4}, () => ({})), {reject: true}]);
  f.capture(); await f.sync(); const best = f.clock.best;
  f.time += 15000; f.capture(); await f.sync();
  assert.equal(f.clock.best, best);
  assert.ok([...f.timers.values()].some(timer => timer.due === f.clock.lastAttempt + 5000),
    'an ageing mapping is retried early, with the five-second request budget intact');
  f.clock.destroy();
});

test('a slower warm probe cannot replace a better recent calibration or renew its age', async () => {
  const f = fixture([...Array.from({length: 4}, () => ({rtt: 2})), {rtt: 18, offset: 700}]);
  f.capture(); await f.sync();
  const original = f.clock.best;
  await f.advance(15001);
  assert.equal(f.calls, 5);
  assert.equal(f.clock.best, original);
  const sample = f.capture().timing;
  assert.ok(sample.calibration_age_ms >= 15000, 'the old sample is not relabeled as fresh');
  assert.equal(sample.sampled_host_mono_ms, f.time + 500);
  f.clock.destroy();
});

test('the window promotes the next best live probe when its minimum expires', async () => {
  const f = fixture([...Array.from({length: 4}, () => ({rtt: 2})),
    {rtt: 12, offset: 600}, {rtt: 18, offset: 700}]);
  f.capture(); await f.sync();
  const original = f.clock.best;
  await f.advance(15001);
  const next = f.clock.calibrations.at(-1);
  // Isolate selection from the newly earlier refresh cadence: keep a newer,
  // slower reply while the old minimum crosses the page's 28s deadline.
  f.clock.suspended = true; f.clock.cancelWork();
  f.time = original.at + 28001;
  f.clock.remember([{at: f.time - 1, rtt: 18, offset: 700, epoch: 'epoch-a'}]);
  assert.equal(f.calls, 5);
  assert.equal(f.clock.best, next, 'a retained slower probe beats the latest probe after the old minimum expires');
  assert.equal(f.clock.best.rtt, 12);
  assert.equal(f.capture().timing.sampled_host_mono_ms, f.time + 600);
  assert.ok(f.clock.calibrations.length <= 16);
  assert.ok(f.clock.calibrations.every(sample => f.time - sample.at <= 28000));
  f.clock.destroy();
});

test('a pause over 40 seconds keeps the first resumed media sample precise without a heartbeat', async () => {
  const f = fixture(); f.capture(); await f.sync();
  assert.equal(f.calls, 4, 'initial calibration takes a bounded cold round');
  await f.advance(45000); // No captures while the song is paused or loading.
  assert.equal(f.calls, 6, 'only one request per 15-second warm interval');
  const resumed = f.capture(() => 12.5);
  assert.equal(resumed.timing.status, 'calibrated');
  assert.equal(resumed.value, 12.5);
  assert.equal(resumed.timing.sampled_host_mono_ms, f.time + 500);
  assert.equal(f.calls, 6, 'resume does not wait for a new round or another observation');
  f.clock.destroy();
});

test('idle warming slows when hidden, stops on permission off, and restarts on enable', async () => {
  const f = fixture(); f.capture(); await f.sync();
  f.document.hidden = true; f.listeners.get('visibilitychange')();
  assert.ok([...f.timers.values()].some(timer => timer.ms === 20000));
  const hiddenCalls = f.calls;
  await f.advance(45000); f.capture(); await f.sync();
  assert.equal(f.calls, hiddenCalls + 2, 'hidden Host makes one qualified probe per 20-second interval');
  assert.equal(f.capture().timing.status, 'calibrated');
  f.document.hidden = false; f.listeners.get('visibilitychange')(); await f.sync();
  assert.equal(f.capture().timing.status, 'calibrated');
  f.togglePermission(false);
  assert.equal(f.clock.enabled, false); assert.equal(f.timers.size, 0);
  const offCalls = f.calls; await f.advance(45000); assert.equal(f.calls, offCalls);
  f.togglePermission(true); await f.sync();
  assert.equal(f.calls, offCalls + 4, 'a committed on transition restarts without a media event');
  await f.advance(15001); assert.equal(f.calls, offCalls + 5);
  f.clock.destroy(); assert.equal(f.observerDisconnected, true);
});

test('a throttled hidden timer makes one probe without trusting an expired mapping or catching up', async () => {
  const f = fixture(); f.capture(); await f.sync();
  f.document.hidden = true; f.listeners.get('visibilitychange')();
  const pending = [...f.timers.values()].find(timer => timer.ms === 20000);
  const calls = f.calls;
  f.time += 60000; // Browser suspension/throttling: the callback has not run.
  assert.equal(f.capture().timing.status, 'uncalibrated', 'do not extend the 30-second quality budget');
  await f.sync();
  assert.equal(f.calls, calls + 1, 'even an expired hidden calibration gets only one probe');
  const after = f.calls;
  pending.fn(); await f.sync();
  assert.equal(f.calls, after, 'a late duplicate wake-up cannot bypass the interval');
  assert.equal(f.capture().timing.status, 'calibrated');
  f.togglePermission(false);
  assert.equal(f.timers.size, 0);
  await f.advance(60000); assert.equal(f.calls, after);
  f.togglePermission(true); await f.sync();
  assert.equal(f.calls, after + 1, 'enabling a hidden Host never runs a cold burst');
  f.clock.destroy();
});

test('default warm transport resolves the Host JSON bridge lazily without app.js wiring changes', async () => {
  const f = fixture(); const request = f.clock.request; f.clock.destroy();
  f.context.fetchHostApi = request;
  f.context.fetch = () => {throw Error('native JSON bridge must be preserved');};
  const clock = new f.context.BilikaraHostObservationClock.HostClock({now: () => f.time,
    setTimeout: f.context.setTimeout, clearTimeout: f.context.clearTimeout, document: {hidden: false}, window: {}});
  clock.setEnabled(true); await f.sync(clock);
  assert.equal(f.calls, 4); assert.equal(clock.best.epoch, 'epoch-a'); clock.destroy();
});

test('a hidden/uninitialized settings group does not warm from its placeholder switch', async () => {
  const f = fixture(); f.group.hidden = true;
  f.togglePermission(true); await f.sync(); assert.equal(f.calls, 0);
  f.group.hidden = false; f.togglePermission(true); await f.sync();
  assert.equal(f.calls, 4, 'the committed Native Host settings projection starts calibration');
  f.clock.destroy();
});

test('partial rounds retain a qualified minimum on 429/offline, but never after 403', async () => {
  for (const failure of [{status: 429}, {reject: true}, {status: 403}]) {
    const f = fixture([{rtt: 8}, {rtt: 2}, failure]);
    f.capture(); await f.sync();
    assert.equal(f.calls, 3);
    if (failure.status === 403) {
      assert.equal(f.clock.best, null); assert.equal(f.capture().timing.status, 'uncalibrated');
    } else {
      assert.equal(f.clock.best.rtt, 2); assert.equal(f.capture().timing.status, 'calibrated');
    }
    f.clock.destroy();
  }
});

test('Host page loads its timing helper before app.js', () => {
  const html = readFileSync(new URL('../static/index.html', import.meta.url), 'utf8');
  assert.ok(html.indexOf('src="/host-observation-clock.js"') < html.indexOf('src="/app.js"'));
});

test('clock lifecycle handlers never dispatch shared events or request a Host state/login refresh', async () => {
  const f = fixture();
  const unexpected = () => {assert.fail('clock lifecycle must not trigger a shared refresh/event');};
  f.context.fetchState = f.context.pollHostState = f.context.dispatchEvent = unexpected;
  f.context.focus = f.document.dispatchEvent = unexpected;
  f.clock.window = f.context;
  f.capture(); await f.sync();
  f.document.hidden = true; f.listeners.get('visibilitychange')();
  f.document.hidden = false; f.listeners.get('visibilitychange')();
  f.clock.onResume(); await f.sync();
  assert.equal(f.clock.best.epoch, 'epoch-a'); f.clock.destroy();
});
