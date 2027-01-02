import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import test from 'node:test';

const source = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
const observation = source.slice(source.indexOf('function observedHostPlayerStatus('), source.indexOf('function nextHostPlayerStatusSequence('));
const sender = source.slice(source.indexOf('function sendHostPlayerStatus('), source.indexOf('function reportPlayerStatus('));
function fixture(withClock = true) {
  let now = 1000, position = 12, reads = 0;
  const session = {readyCommitted: true, phase: 'playing', logicalPlayIntent: true, playbackGeneration: 1};
  const video = {get currentTime() {reads++; return position;}, duration: 90};
  const audio = {ended: false}; session.video = video; session.audio = audio;
  const state = {hostPlaybackSession: session, data: {capabilities: {ear_monitor: true}}};
  const requests = [];
  const fetchHostApi = () => {throw Error('the sampler must pass the transport without making its own request');};
  const context = {state, playerStatusMaxSeconds: 21600, fetchHostApi,
    isCurrentHostPlaybackSession: value => value === state.hostPlaybackSession,
    hostPlaybackSessionObservedPlaying: () => !video.paused,
    shouldHoldCurrentItemForTransition: () => session.transitionHold === true,
    networkOutputOwnsPlayback: () => false,
    apiPost: (_route, payload) => new Promise(resolve => requests.push({payload, resolve}))};
  if (withClock) context.BilikaraHostObservationClock = {capture(read, options) {
    assert.equal(options.request, fetchHostApi); assert.equal(options.enabled, state.data.capabilities.ear_monitor);
    const sample = now, value = read();
    return {value, timing: Object.freeze({version: 1, status: options.enabled ? 'calibrated' : 'disabled',
      sampled_host_mono_ms: sample, clock_epoch: 'test-epoch', rtt_ms: 2, calibration_age_ms: 0, sample_span_ms: 0})};
  }};
  const api = runInNewContext(observation + sender + ';({observe:observedHostPlayerStatus,send:sendHostPlayerStatus})', context);
  return {api, session, video, state, requests, observe: () => api.observe('item', session, video, audio),
    get reads() {return reads;}, set now(value) {now = value;}, set position(value) {position = value;}};
}

test('actual Host observation samples currentTime exactly once with its timing and existing phase/intent', () => {
  const f = fixture(), report = f.observe();
  assert.equal(f.reads, 1); assert.equal(report.current_time, 12);
  assert.equal(report.observation_timing.sampled_host_mono_ms, 1000);
  assert.equal(report.observed_phase, 'playing'); assert.equal(report.is_paused, false);
  assert.equal(report.play_intent, true); assert.equal(report.duration, 90);
  f.video.paused = true;
  assert.equal(f.observe().is_paused, true);
  f.state.data.capabilities.ear_monitor = false;
  assert.equal(f.observe().observation_timing.status, 'disabled');
});

test('Host publishes transition hold metadata without changing phase, intent or playback', () => {
  const f = fixture(); f.video.paused = true; f.session.phase = 'ready-paused'; f.session.transitionHold = true;
  const report = f.observe();
  assert.equal(report.transition_hold, true); assert.equal(report.observed_phase, 'ready-paused');
  assert.equal(report.play_intent, true); assert.equal(f.video.paused, true);
  f.session.transitionHold = false; f.video.paused = false; f.session.phase = 'playing';
  assert.equal(f.observe().transition_hold, false);
});

for (const delay of [0, 50, 500]) test(`status sender preserves sampled time through ${delay}ms pending delivery`, async () => {
  const f = fixture();
  f.api.send(f.session, {...f.observe(), status_sequence: 1}, 'first');
  f.now = 1010; f.position = 12.01;
  const pending = {...f.observe(), status_sequence: 2};
  f.api.send(f.session, pending, 'second');
  assert.equal(f.requests.length, 1);
  f.now = 1010 + delay; f.position = 100;
  f.requests[0].resolve({accepted: true});
  for (let index = 0; index < 8 && f.requests.length < 2; index++) await Promise.resolve();
  assert.equal(f.requests.length, 2);
  assert.equal(f.requests[1].payload.current_time, 12.01);
  assert.equal(f.requests[1].payload.observation_timing.sampled_host_mono_ms, 1010);
  assert.equal(f.reads, 2, 'sending must not resample an old position or timing');
  f.requests[1].resolve({accepted: true}); await f.session.playerStatusRequest;
});

test('legacy helper absence preserves payload shape and stale/unready sessions do not sample', () => {
  const legacy = fixture(false), report = legacy.observe();
  assert.equal(report.current_time, 12); assert.equal(legacy.reads, 1);
  assert.equal(Object.hasOwn(report, 'observation_timing'), false);
  const f = fixture(); f.session.readyCommitted = false;
  assert.equal(f.observe(), null); assert.equal(f.reads, 0);
  f.session.readyCommitted = true; f.state.hostPlaybackSession = null;
  assert.equal(f.observe(), null); assert.equal(f.reads, 0);
});

test('only a buffer that is known to be short holds back the preparation of the next local song', () => {
  const f = fixture(), { video, session } = f, { audio } = session;
  const media = (readyState, ...ranges) => ({ readyState, duration: 90, ended: false, seeking: false,
    buffered: { length: ranges.length, start: i => ranges[i][0], end: i => ranges[i][1] } });
  const report = (picture, sound = media(4, [0, 90])) => {
    Object.assign(video, picture, { duration: 90 });
    Object.assign(audio, sound, { currentTime: 12 });
    return f.observe().local_cache_hold;
  };
  assert.equal(report(media(4, [0, 90])), undefined, 'a queue without local songs sends no hint');
  f.state.data.capabilities.local_videos = 1;
  f.state.data.playlist = [{ media_source: { provider: 'local' } }];
  assert.equal(report(media(4, [0, 90])), false);
  assert.equal(report(media(4, [0, 12.5])), true);
  assert.equal(report(media(4, [30, 90])), true);
  assert.equal(report(media(4), media(4, [0, 12.5])), true);
  assert.equal(report(media(2)), true);
  // WebKit reads a short file to its end and then names no range at all.
  assert.equal(report(media(4)), false);
});
