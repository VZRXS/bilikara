import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import test from 'node:test';

const source = readFileSync(new URL('../static/host-observation-clock.js', import.meta.url), 'utf8');
function fixture(samples = []) {
  let time = 1000, calls = 0, nextTimer = 0;
  const timers = new Map(), listeners = new Map();
  const document = {hidden: false, addEventListener: (name, fn) => listeners.set(name, fn),
    removeEventListener: name => listeners.delete(name)};
  const setTimeout = (fn, ms) => { const id = ++nextTimer; timers.set(id, {fn, ms}); return id; };
  const clearTimeout = id => timers.delete(id);
  const context = {performance: {now: () => time}, setTimeout, clearTimeout, AbortController,
    Date: {now() { throw Error('Wall clock must not participate'); }}};
  runInNewContext(source, context);
  const request = async (url, options) => {
    assert.equal(url, '/api/ear-monitor/clock'); assert.ok(options.signal);
    assert.equal(options.cache, 'no-store');
    const sample = samples[calls++] || {};
    if (sample.reject) throw Error('offline');
    const start = time, rtt = sample.rtt ?? 2;
    time += rtt;
    return {ok: !sample.status, status: sample.status || 200, json: async () => ({ok: true,
      data: {host_mono_ms: start + rtt / 2 + (sample.offset ?? 500), clock_epoch: sample.epoch ?? 'epoch-a'}})};
  };
  const clock = new context.BilikaraHostObservationClock.HostClock({now: () => time, request,
    setTimeout, clearTimeout, AbortController, document, window: {}});
  const capture = (read = () => 12, enabled = true) => clock.capture(read, {enabled});
  return {clock, capture, timers, listeners, document, context,
    get calls() {return calls;}, get time() {return time;}, set time(value) {time = value;}};
}

test('Host clock chooses minimum RTT, freezes the media sample and ignores wall-clock time', async () => {
  const f = fixture([20, 8, 4, 2, 10, 6, 12, 8].map(rtt => ({rtt})));
  assert.equal(f.capture().timing.status, 'uncalibrated');
  await f.clock.synchronize();
  assert.equal(f.calls, 8); assert.equal(f.clock.best.rtt, 2);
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

test('Host timing rejects coarse samples, backwards time, stale calibration and poor RTT', async () => {
  const f = fixture(); f.capture(); await f.clock.synchronize();
  assert.equal(f.capture(() => {f.time += 6; return 1;}).timing.status, 'sampling_gap');
  f.time += 30001;
  assert.equal(f.capture().timing.status, 'uncalibrated');
  await f.clock.synchronize();
  f.time -= 100;
  assert.equal(f.capture().timing.status, 'uncalibrated');
  f.clock.destroy();
  const slow = fixture(Array.from({length: 8}, () => ({rtt: 21})));
  slow.capture(); await slow.clock.synchronize();
  assert.equal(slow.capture().timing.status, 'uncalibrated');
  assert.equal(slow.clock.best, null); slow.clock.destroy();
});

test('new epoch clears prior mappings and a round never mixes process epochs', async () => {
  const f = fixture([{rtt: 1, epoch: 'old'}, ...Array.from({length: 7}, () => ({rtt: 4, epoch: 'new', offset: 900}))]);
  f.capture(); await f.clock.synchronize();
  assert.equal(f.clock.best.epoch, 'new'); assert.equal(f.clock.best.rtt, 4);
  assert.equal(f.capture().timing.sampled_host_mono_ms, f.time + 900);
  f.clock.destroy();
});

test('permission off stops probes and a later enable can recover from 403', async () => {
  const f = fixture([{status: 403}]);
  assert.equal(f.capture(() => 1, false).timing.status, 'disabled'); assert.equal(f.calls, 0);
  f.capture(); await f.clock.synchronize();
  assert.equal(f.calls, 1); assert.equal(f.clock.blocked, true);
  f.time += 1000; f.capture(); await f.clock.synchronize(); assert.equal(f.calls, 1);
  f.time += 5000; f.capture(); await f.clock.synchronize();
  assert.equal(f.calls, 9); assert.equal(f.capture().timing.status, 'calibrated');
  f.capture(() => 1, false); assert.equal(f.calls, 9);
  f.capture(); await f.clock.synchronize(); assert.equal(f.calls, 17);
  f.clock.destroy();
});

test('Host background keeps valid samples; resume invalidates mapping and destroy removes handlers', async () => {
  const f = fixture(); f.capture(); await f.clock.synchronize();
  f.document.hidden = true; f.listeners.get('visibilitychange')();
  assert.equal(f.capture().timing.status, 'calibrated', 'minimizing Host must not stop Remote ear monitoring');
  f.document.hidden = false; f.listeners.get('visibilitychange')(); await f.clock.synchronize();
  assert.equal(f.capture().timing.status, 'calibrated');
  f.clock.destroy(); assert.equal(f.listeners.size, 0); assert.equal(f.timers.size, 0);
});

test('request timeout uses AbortController and an invalidated reply cannot block a new calibration', async () => {
  const f = fixture(); let resolve;
  f.clock.request = (_url, {signal}) => new Promise((done, reject) => {
    resolve = done; signal.addEventListener('abort', () => reject(Error('aborted')), {once: true});
  });
  f.capture();
  const timeout = [...f.timers.values()].find(timer => timer.ms === 1000); assert.ok(timeout);
  timeout.fn(); await f.clock.synchronize();
  assert.equal(f.clock.best, null);
  f.clock.invalidate(); f.clock.blocked = false;
  f.clock.request = () => new Promise(done => {resolve = done;}); // Deliberately ignores abort.
  f.capture(); const old = f.clock.inFlight; f.clock.invalidate();
  resolve({ok: false, status: 403}); await old;
  assert.equal(f.clock.blocked, false); f.clock.destroy();
});

test('a temporary failed round retains a fresh mapping and refresh work expires with its active lease', async () => {
  const f = fixture([...Array.from({length: 8}, () => ({})), {reject: true}]);
  f.capture(); await f.clock.synchronize(); const best = f.clock.best;
  f.time += 5000; f.capture(); await f.clock.synchronize();
  assert.equal(f.clock.best, best);
  f.time += 10001;
  const before = f.calls; await f.clock.synchronize(); assert.equal(f.calls, before);
  f.clock.destroy();
});

test('partial rounds retain a qualified minimum on 429/offline, but never after 403', async () => {
  for (const failure of [{status: 429}, {reject: true}, {status: 403}]) {
    const f = fixture([{rtt: 8}, {rtt: 2}, failure]);
    f.capture(); await f.clock.synchronize();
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
