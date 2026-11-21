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
