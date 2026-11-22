// W1 end-to-end LAN ear monitor against a real Rust Host, the real Host page and a real LAN Remote page running the
// actual static/remote-ear-monitor.js engine (no stubs). Plan §1.2 anchor, §1.3 clock, §1.4 tracks/audio, §1.5
// propagation, §2 browser limits.
//
// Harness (test-only, no product code is changed or rewritten):
// - The Remote's engine-created <audio> is captured through Document.prototype.createElement so its clock can be read.
// - Chromium: every real start of the ear-monitor source is delayed by START_DELAY_MS (injected start latency, §2,
//   plan §4.1 W1): the engine must measure it and still align.
// - Chromium: headless Chromium's default media-element output has no real-time audio device; its currentTime drifted
//   (slope 0.985–1.006, residual up to 110 ms, engine seek loops) in W1 calibration. The Remote element is therefore
//   routed through an AudioContext, whose render clock is real time (slope 1.000, residual ≈ 12 ms), and positions
//   are read on that clock ("Chromium AudioContext time", plan §4.1 W1).
// - WebKit (Linux, headless): the same calibration measured an unusable media clock (slope 1.036, residual 360 ms;
//   AudioContext routing reads ≈ 1 s ahead). Its audible-position tolerance is not asserted (U10: Playwright WebKit
//   AudioContext/media environment limitation); every other WebKit assertion runs.
//
// Time base: every cross-page instant is on the Host monotonic clock (plan §1.3): each page measures its own offset
// through /api/ear-monitor/clock and stamps performance.now() + offset. Wall-clock stamps (timeOrigin) are not used:
// WSL steps its wall clock, so pages created at different times disagreed by 2.2–3.0 s in W1 runs.
//
// Tolerances (all positions in ms, on that common clock):
// - EXTRAP = 20 + RTT/2. The Remote projection (the engine's public projectAnchor with the Remote's own clock estimate)
//   is compared with the Host's observed position (Host video currentTime). The Host stamps an anchor on receipt of
//   the status POST whose position it captured at send (plan §1.2), so the projection lags by that anchor's transport.
//   The test measures it per anchor (anchor host_mono_ms − the POST's send instant, both on the Host clock) and asserts
//   the residual (projection error + transport) — the Remote's own extrapolation — within 20 ms (T0: ≈ 6 ms, 3×) plus
//   the clock-sync bound RTT/2. Under CI-parallel load transport measured 12–57 ms and the raw error equalled −transport
//   to ≈ 1 ms; the transport range is printed (W1-diag), not counted against the Remote.
// - Audible alignment (Chromium): the engine treats |error| < 20 ms as aligned, corrects 20–80 ms by playbackRate and
//   seeks above 80 ms (limits.rateThreshold/seekThreshold). Median |error| ≤ 20 + AudioContext quantum residual 15 +
//   EXTRAP; every sample ≤ 80 + EXTRAP (nothing beyond the seek threshold survives a correction). Samples whose anchor
//   arrived later than EXTRAP (a Host-side delivery delay; up to 426 ms under CI-parallel load) cannot judge audible
//   alignment against the Host and are excluded from it (counted in W1-diag); their residual is still asserted.
// - Propagation: Remote reaction to a Host pause within 500 ms (plan C1 threshold; T0 pause reports arrive in ≤ 5 ms),
//   to a resume within 500 ms + START_DELAY_MS (T0 resume `playing` reports ≤ 118 ms), and to a song change within
//   3000 ms (T0 report 78 ms, plus the new track catalog and source load).
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {after, before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root, runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {HttpClient, RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const linux = process.platform === 'linux';
const START_DELAY_MS = 300;
const PAUSE_MS = 500, SONG_CHANGE_MS = 3000;
const resumeLimit = engineName => 500 + (engineName === 'chromium' ? START_DELAY_MS : 0);
const cleanup = [];
let alpha, media;

before(async () => {
  if (!linux) return;
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  // Loop the BBDown fixtures to 90 s so pause/seek/song-change steps never reach the end of a song.
  media = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-w1-media-'));
  cleanup.push(() => rmSync(media, {recursive: true, force: true}));
  for (const [fixture, name] of [['video-reordered-start.mp4', 'video.mp4'], ['audio.m4a', 'audio.m4a']]) {
    const result = await runNative('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', '-stream_loop', '-1', '-i',
      path.join(root, 'tests/fixtures/bbdown', fixture), '-t', '90', '-c', 'copy', path.join(media, name)], process.env, 30000);
    assert.equal(result.status, 0, result.stderr);
  }
}, {timeout: 600000});
after(async () => { for (const close of cleanup.reverse()) await close(); });

async function startHost() {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-w1-'));
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), path.join(media, 'video.mp4'),
    path.join(media, 'audio.m4a'), '3'], isolatedEnvironment(home), true);
  cleanup.push(async () => { await host.close(); rmSync(home, {recursive: true, force: true}); });
  return host;
}

// Desktop single-screen Host page: its split player reports the observations the anchor is built from.
async function openHost(t, browser, host) {
  const context = await browser.newContext({viewport: {width: 1280, height: 800}, locale: 'zh-CN'});
  t.after(() => context.close());
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => {
    localStorage.setItem('bilikara.update.automatic', 'false');
    window.__hostEvents = []; window.__statusPosts = [];
    // Record each player-status POST (diagnostics): capture/send time, completion, sequence and position.
    const originalFetch = window.fetch;
    window.fetch = function (input, init) {
      const url = String(input?.url || input);
      if (!url.includes('/api/player/status') || init?.method !== 'POST') return originalFetch.apply(this, arguments);
      let body = {}; try { body = JSON.parse(init.body); } catch { /* Not JSON. */ }
      // queued: playback time between capture (current_time) and this send. The Host keeps one pending status while an
      // earlier POST is in flight (sendHostPlayerStatus), so a payload may leave after its capture.
      const video = typeof state === 'undefined' ? null : state.hostPlaybackSession?.video;
      const queued = video && !video.paused && Number.isFinite(body.current_time) ? Math.max(0, (video.currentTime - body.current_time) * 1000) : 0;
      const entry = {seq: body.status_sequence, t: body.current_time, phase: body.observed_phase, queued, sent: (performance.now() + (window.__monoOffset ?? NaN))};
      window.__statusPosts.push(entry); if (window.__statusPosts.length > 40) window.__statusPosts.shift();
      return originalFetch.apply(this, arguments).then(response => { entry.done = (performance.now() + (window.__monoOffset ?? NaN)); entry.status = response.status; return response; });
    };
    // U1: the Host may hold its video for audio (holdVideoForAudio); while held the observed position stops under
    // the anchor. Record hold transitions so such samples are attributed to the Host, not to the Remote.
    let held = false;
    setInterval(() => {
      const now = typeof state === 'undefined' ? false : Boolean(state.localVideoHeldForAudio);
      if (now !== held) { held = now; window.__hostEvents.push({type: held ? 'hold' : 'release', at: (performance.now() + (window.__monoOffset ?? NaN))}); }
    }, 5);
    for (const type of ['pause', 'playing', 'waiting', 'seeking', 'seeked']) document.addEventListener(type, event => {
      if (event.target instanceof HTMLVideoElement) window.__hostEvents.push({type, at: (performance.now() + (window.__monoOffset ?? NaN)),
        item: event.target.dataset.playerItemId || '', t: event.target.currentTime});
    }, true);
  });
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (url.pathname === '/') {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => { const s = state.hostPlaybackSession; return s?.video && !s.video.paused && s.video.currentTime > .3; },
    null, {timeout: 30000}).catch(async () => assert.fail(`Host playback did not start within 30 s: ${JSON.stringify(await page.evaluate(() => {
    const s = state.hostPlaybackSession;
    return {phase: s?.phase, item: state.data?.current_item?.id, cache: state.data?.current_item?.cache_status, start: state.localPlaybackStartState,
      video: s?.video && {paused: s.video.paused, t: s.video.currentTime, rs: s.video.readyState, error: s.video.error?.code},
      audio: s?.audio && {paused: s.audio.paused, t: s.audio.currentTime, rs: s.audio.readyState}};
  }))}`));
  await pageClock(page);
  return {page, errors};
}

let remotes = 0;
async function openRemote(t, browser, host, engineName) {
  const name = `Ear W1 ${++remotes}`;
  await host.api('/api/session-users/add', {name});
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, isMobile: engineName === 'chromium', locale: 'zh-CN'});
  t.after(() => context.close());
  await context.addInitScript(({delay, routeAudioContext}) => {
    window.__earAudio = []; window.__earEvents = []; window.__earStarts = [];
    const create = Document.prototype.createElement, play = HTMLMediaElement.prototype.play;
    const isEar = element => String(element.currentSrc || element.src).includes('/api/ear-monitor/');
    Document.prototype.createElement = function (tag, ...rest) {
      const element = create.call(this, tag, ...rest);
      if (String(tag).toLowerCase() !== 'audio') return element;
      window.__earAudio.push(element);
      for (const type of ['pause', 'playing', 'seeked']) element.addEventListener(type, () => {
        if (isEar(element)) window.__earEvents.push({type, at: (performance.now() + (window.__monoOffset ?? NaN)), t: element.currentTime,
          muted: element.muted, src: element.currentSrc});
      });
      if (routeAudioContext) element.addEventListener('loadstart', () => {
        if (!isEar(element) || element.__earRouted) return;
        element.__earRouted = true;
        const context = new AudioContext();
        context.createMediaElementSource(element).connect(context.destination);
        void context.resume();
        window.__earContext = context;
      });
      return element;
    };
    // Injected start latency: the real play() of the ear-monitor source begins START_DELAY_MS later. The unlock
    // gesture's silent clip is never delayed.
    HTMLMediaElement.prototype.play = function () {
      if (!isEar(this) || !delay) return play.call(this);
      window.__earStarts.push(performance.now());
      return new Promise(resolve => setTimeout(resolve, delay)).then(() => play.call(this));
    };
  }, {delay: engineName === 'chromium' ? START_DELAY_MS : 0, routeAudioContext: engineName === 'chromium'});
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => {
    // WebKit reports a fetch cancelled through AbortController (the engine aborts its own HEAD probe when the track
    // changes, and catches the rejection) as "Fetch API cannot load … due to access control checks". Not a page error.
    // Playwright's WebKit splits that text at its first colon into name/message, so match the joined form.
    const text = `${error.name}: ${error.message}`;
    if (engineName === 'webkit' && /^Fetch API cannot load http: ?\/\/?\S+ due to access control checks\.$/.test(text)) return;
    errors.push(`${text} @ ${String(error.stack || '').split(/\r?\n/).slice(0, 3).join(' | ')}`);
  });
  page.on('console', message => { if (message.type() === 'error' && /Content Security Policy/i.test(message.text())) errors.push(message.text()); });
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
  await page.evaluate(async name => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name, claim: true})), name);
  await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  await pageClock(page);
  await traceStatus(page);
  return {page, errors, context};
}

// Record every published engine status (R2's onChange model) with its wall-clock time.
async function traceStatus(page) {
  await page.waitForFunction(() => typeof remoteEarMonitorModel !== 'undefined');
  await page.evaluate(() => {
    window.__earTrace = [];
    let last = '';
    const sample = () => {
      const status = remoteEarMonitorModel.status;
      if (status !== last) { last = status; window.__earTrace.push({status, at: (performance.now() + (window.__monoOffset ?? NaN))}); }
    };
    sample(); setInterval(sample, 10);
  });
}

async function openSheet(page) {
  await page.evaluate(() => {
    const open = document.querySelector('.playback-sheet-body:not([inert])')?.getClientRects().length > 0;
    if (!open && !openPlaybackSheet({animate: false})) throw Error(`playback sheet unavailable: ${JSON.stringify({modal: anotherRemoteModalIsOpen(),
      dialogs: [...document.querySelectorAll('dialog[open], [aria-modal="true"]:not([hidden])')].map(node => node.id || node.className)})}`);
  });
  await page.locator('.playback-sheet-body:not([inert])').waitFor({state: 'visible'});
  await page.locator('#remote-ear-monitor').waitFor({state: 'visible'});
}

const model = page => page.evaluate(() => remoteEarMonitorModel);
const traceSince = (page, at) => page.evaluate(at => window.__earTrace.filter(entry => entry.at >= at).map(entry => entry.status), at);
const now = page => page.evaluate(() => performance.now() + window.__monoOffset);
const waitStatus = (page, status, timeout) => page.waitForFunction(status => remoteEarMonitorModel.status === status, status, {timeout})
  .catch(async () => assert.fail(`Remote did not reach ${status} within ${timeout} ms: ${JSON.stringify(await page.evaluate(() => ({
    trace: window.__earTrace?.slice(-12).map(entry => entry.status), model: remoteEarMonitorModel,
    phase: state.remoteConnectionPhase, hidden: document.getElementById('remote-ear-monitor').hidden})))}`));

// The Remote's own clock estimate: minimum-RTT sample of the Host monotonic clock (plan §1.3). Spaced below the
// per-device rate limit so it never competes with the engine's own synchronisation.
async function remoteClock(page) {
  return pageClock(page);
}

async function pageClock(page) {
  return page.evaluate(async () => {
    let best = null;
    for (let i = 0; i < 6; i++) {
      const t0 = performance.now(), response = await fetch('/api/ear-monitor/clock', {cache: 'no-store'}), t1 = performance.now();
      const data = response.ok ? (await response.json()).data : null;
      if (data) { const sample = {offset: data.host_mono_ms - (t0 + t1) / 2, rtt: t1 - t0}; if (!best || sample.rtt < best.rtt) best = sample; }
      await new Promise(resolve => setTimeout(resolve, 150));
    }
    if (!best) throw Error('clock unavailable');
    window.__earOffset = window.__monoOffset = best.offset;
    // Leave the Host's one-second per-device clock window (§1.6, ≤ 10 requests/s) before the engine's own 8-sample
    // synchronisation, so this harness never makes the engine's clock requests fail with 429.
    await new Promise(resolve => setTimeout(resolve, 1100));
    return best;
  });
}

const earAudioIndex = page => page.evaluate(() => {
  const elements = window.__earAudio.filter(element => String(element.currentSrc || element.src).includes('/api/ear-monitor/'));
  return {count: window.__earAudio.length, ear: elements.length, index: window.__earAudio.indexOf(elements[0]),
    src: elements[0]?.currentSrc || '', paused: elements[0]?.paused, muted: elements[0]?.muted};
});

// One synchronized observation: Host video position (observed position) interpolated to the Remote sample instant.
async function alignment(host, remote) {
  const hostSample = () => host.evaluate(() => {
    const video = state.hostPlaybackSession?.video;
    return {at: performance.now() + window.__monoOffset, v: video?.currentTime, paused: video?.paused, seeking: video?.seeking};
  });
  const h1 = await hostSample();
  const r = await remote.evaluate(() => {
    const element = window.__earAudio.find(node => String(node.currentSrc || node.src).includes('/api/ear-monitor/'));
    const local = performance.now();
    const projection = BilikaraEarMonitor.projectAnchor(state.data, local + window.__earOffset, {leadMs: remoteEarMonitorModel.leadMs});
    return {at: local + window.__monoOffset, t: element?.currentTime, paused: element?.paused, muted: element?.muted,
      projection: projection?.position, playing: projection?.playing, lead: remoteEarMonitorModel.leadMs / 1000, status: remoteEarMonitorModel.status,
      anchor: (({paused, play_intent: intent, status_sequence: seq, host_mono_ms: mono, audio_time: audio, media_time: media, av_delay_ms: av}) =>
        ({paused, intent, seq, age: Math.round(local + window.__earOffset - mono), audio, media, av}))(state.data.player_status?.anchor || {}),
      anchorMono: state.data.player_status?.anchor?.host_mono_ms,
      avDelay: state.data.player_settings?.av_delay,
      phase: state.data.player_status?.observed_phase};
  });
  const h2 = await hostSample();
  // The Host's own split-player corrections (seeks, waiting, U1 video holds) move its video; until the next
  // observation arrives the observed position has moved under the anchor. Such samples are excluded (and reported),
  // not counted as Remote error.
  const hostCorrection = await host.evaluate(({from, to}) => Boolean(state.localVideoHeldForAudio)
    || window.__hostEvents.some(entry => ['seeking', 'waiting', 'hold', 'release'].includes(entry.type) && entry.at >= from && entry.at <= to),
  {from: h1.at - 400, to: h2.at});
  // Observation transport: the Host stamps the anchor when the status POST arrives (plan §1.2), while its position
  // was captured in the Host page before the POST was sent: (receipt − send), both on the Host clock, plus the
  // playback time the captured payload waited before its send.
  const transport = await host.evaluate(({seq, mono}) => {
    const post = [...window.__statusPosts].reverse().find(entry => entry.seq === seq);
    const value = post ? mono - post.sent + post.queued : NaN;
    return Number.isFinite(value) ? value : null;
  }, {seq: r.anchor.seq, mono: r.anchorMono});
  const v = h1.v + (h2.v - h1.v) * (r.at - h1.at) / Math.max(1e-6, h2.at - h1.at);
  const extrap = (r.projection - r.lead - v) * 1000;
  // residual: the Remote's own extrapolation error once the measured transport of the anchor in use is removed.
  // measured: the anchor's own status POST was found and its transport is a finite number. An unmeasured sample has no
  // residual and never counts as valid (it is resampled).
  const measured = Number.isFinite(transport);
  return {extrap, measured, residual: measured ? extrap + transport : NaN, audible: (r.t - r.lead - v) * 1000, hostPaused: h1.paused || h2.paused,
    hostSeeking: h1.seeking || h2.seeking, hostCorrection, transport, anchor: r.anchor, avDelay: r.avDelay, phase: r.phase, remotePaused: r.paused, remoteMuted: r.muted, status: r.status, gap: h2.at - h1.at};
}

const median = values => { const sorted = [...values].sort((a, b) => a - b); return sorted[Math.floor(sorted.length / 2)]; };

// Poll (bounded) until the Remote is audibly aligned, then assert a 10-sample window.
async function assertAligned(label, hostPage, remote, engineName, tolerance) {
  const audibleChecked = engineName === 'chromium';
  // A late anchor (transport beyond the projection basis, i.e. > 3× T0's unloaded transport) moves the Remote's target
  // by that Host-side delay; the Remote is still checked on its residual, but the sample cannot judge audible alignment
  // against the Host. Under CI-parallel load transport measured 2–426 ms (5 passes), unloaded 1–7 ms.
  const late = entry => entry.measured && entry.transport > tolerance.extrap;
  const settleBy = Date.now() + 15000, recent = [];
  for (;;) {
    const sample = await alignment(hostPage, remote);
    recent.push(sample);
    const tail = recent.filter(entry => entry.measured && !late(entry)).slice(-3);
    const settled = tail.length === 3 && tail.every(entry => !entry.hostPaused && !entry.hostCorrection && !entry.hostSeeking && !entry.remotePaused && !entry.remoteMuted
      && Math.abs(entry.residual) <= tolerance.extrap && (!audibleChecked || Math.abs(entry.audible) <= tolerance.median)
      && ['aligned', 'aligning'].includes(entry.status));
    if (settled) break;
    if (Date.now() > settleBy) assert.fail(`${label}: Remote did not settle within 15 s: ${JSON.stringify(recent.slice(-4))} host: ${JSON.stringify(await hostPage.evaluate(() => {
      const session = state.hostPlaybackSession;
      return {session: {item: session?.video?.dataset.playerItemId, v: session?.video?.currentTime, a: session?.audio?.currentTime, phase: session?.phase,
        held: Boolean(state.localVideoHeldForAudio)}, reported: (({current_time, item_id, observed_phase, anchor}) => ({current_time, item_id, observed_phase, media: anchor?.media_time, seq: anchor?.status_sequence}))(state.data?.player_status || {}),
        current: state.data?.current_item?.id, generation: state.data?.playback_generation,
        videos: [...document.querySelectorAll('video')].map(video => ({item: video.dataset.playerItemId, t: video.currentTime, paused: video.paused, session: video === session?.video})),
        posts: window.__statusPosts.slice(-8).map(entry => ({seq: entry.seq, t: entry.t, phase: entry.phase, ms: entry.done ? Math.round(entry.done - entry.sent) : 'pending',
          ago: Math.round(performance.now() + window.__monoOffset - entry.sent)}))};
    }))}`);
    await new Promise(resolve => setTimeout(resolve, 250));
  }
  const samples = [], excluded = [], lateSamples = [], unmeasured = [];
  for (let attempt = 0; attempt < 30 && samples.length < 10; attempt++) {
    const sample = await alignment(hostPage, remote);
    (sample.hostCorrection || sample.hostSeeking ? excluded : !sample.measured ? unmeasured : late(sample) ? lateSamples : samples).push(sample);
    await new Promise(resolve => setTimeout(resolve, 300));
  }
  // Every non-correction sample, including late ones, must show the Remote's own extrapolation within tolerance.
  const judged = samples.concat(lateSamples);
  const detail = JSON.stringify(samples.map(entry => [Math.round(entry.residual * 10) / 10, Math.round(entry.extrap * 10) / 10,
    Math.round(entry.audible * 10) / 10, entry.status, entry.transport == null ? null : Math.round(entry.transport)]));
  const range = values => values.length ? `${Math.round(Math.min(...values))}..${Math.round(Math.max(...values))}` : '-';
  console.log(`W1-diag ${engineName} ${label}: residual ${range(judged.map(entry => entry.residual))} ms, extrap ${range(judged.map(entry => entry.extrap))} ms, transport ${range(judged.map(entry => entry.transport).filter(Number.isFinite))} ms, corrections ${excluded.length}, late ${lateSamples.length}, unmeasured ${unmeasured.length}`);
  // 30 attempts for 10 valid samples: at most 20 may be set aside, and every valid sample carries its own measurement.
  assert.ok(excluded.length + lateSamples.length + unmeasured.length <= 20,
    `${label}: at most 20 of 30 samples set aside (corrections ${excluded.length}, late ${lateSamples.length}, unmeasured ${unmeasured.length})`);
  assert.equal(samples.length, 10, `${label}: 10 measured samples outside Host corrections (${excluded.length}), late anchors (${lateSamples.length}) and unmeasured transport (${unmeasured.length}): ${detail}`);
  assert.ok(samples.every(entry => entry.measured), `${label}: every valid sample has its anchor's measured transport`);
  assert.ok(judged.every(entry => Math.abs(entry.residual) <= tolerance.extrap),
    `${label}: Remote projection follows the Host observed position within ${tolerance.extrap.toFixed(1)} ms after the anchor's measured transport [residual, extrap, audible, status, transport]: ${detail}`);
  assert.ok(samples.every(entry => !entry.remotePaused && !entry.remoteMuted), `${label}: Remote audio keeps playing audibly: ${detail}`);
  if (audibleChecked) {
    assert.ok(median(samples.map(entry => Math.abs(entry.audible))) <= tolerance.median,
      `${label}: median audible error ≤ ${tolerance.median.toFixed(1)} ms: ${detail}`);
    assert.ok(samples.every(entry => Math.abs(entry.audible) <= tolerance.max), `${label}: every audible error ≤ ${tolerance.max.toFixed(1)} ms: ${detail}`);
  }
  return samples;
}

async function control(remote, action, extra = {}) {
  return remote.evaluate(async ({action, extra}) => apiPost('/api/player/control', {action, item_id: state.data.current_item.id,
    delta_seconds: 0, playback_generation: state.data.playback_generation, ...extra}), {action, extra});
}

const firstHostEvent = (hostPage, type, since, predicate = '') => hostPage.waitForFunction(({type, since, predicate}) => window.__hostEvents.find(entry =>
  entry.type === type && entry.at >= since && (!predicate || entry.item !== predicate)), {type, since, predicate}, {timeout: 15000})
  .then(handle => handle.jsonValue());
const firstEarEvent = (remote, type, since, timeout, filter = {}) => remote.waitForFunction(({type, since, filter}) => window.__earEvents.find(entry =>
  entry.type === type && entry.at >= since && (filter.unmuted ? !entry.muted : true) && (!filter.srcExcludes || !entry.src.includes(filter.srcExcludes))),
{type, since, filter}, {timeout}).then(handle => handle.jsonValue(), async () => assert.fail(`no Remote ${type} event within ${timeout} ms: ${JSON.stringify(
  await remote.evaluate(since => {
    const element = window.__earAudio.find(node => String(node.currentSrc || node.src).includes('/api/ear-monitor/'));
    const status = state.data.player_status;
    return {model: remoteEarMonitorModel.status, trace: window.__earTrace.filter(entry => entry.at >= since).map(entry => entry.status),
      anchor: status?.anchor && {paused: status.anchor.paused, intent: status.anchor.play_intent, seq: status.anchor.status_sequence}, phase: status?.observed_phase,
      audio: element && {paused: element.paused, muted: element.muted, t: element.currentTime, rs: element.readyState},
      events: window.__earEvents.filter(entry => entry.at >= since).map(entry => entry.type)};
  }, since))}`));
const unexpected = statuses => statuses.filter(status => ['resume_required', 'disconnected', 'unavailable', 'off', 'no_tracks', 'output_unavailable'].includes(status));

for (const engine of [chromium, webkit]) {
  const engineName = engine.name();
  test(`${engineName} LAN ear monitor follows a real Host end to end: one gesture, alignment, pause/resume/seek/next, Host switch off [W1]`,
    {skip: !linux, timeout: 360000}, async t => {
      const host = await startHost();
      const browser = await engine.launch({headless: true});
      t.after(() => browser.close());
      const {page: hostPage, errors: hostErrors} = await openHost(t, browser, host);
      let {page: remote, errors} = await openRemote(t, browser, host, engineName);
      const snapshot = await remote.evaluate(() => ({capability: state.data.capabilities?.ear_monitor, mode: window.BilikaraRemoteTransport?.mode,
        anchor: state.data.player_status?.anchor}));
      assert.equal(snapshot.mode, 'local');
      assert.equal(snapshot.capability, true, 'the LAN snapshot advertises the ear monitor');
      assert.equal(snapshot.anchor?.source, 'web', 'the LAN snapshot carries the Host observation anchor');
      await openSheet(remote);

      // 1. A single gesture starts it (§2): one click on the switch, no resume prompt, aligned.
      const clicked = await now(remote);
      await remote.locator('#ear-monitor-toggle').click();
      await waitStatus(remote, 'aligned', 10000).catch(async () => assert.fail(`one click did not reach aligned: ${JSON.stringify({
        trace: await traceSince(remote, clicked), model: await model(remote), audio: await earAudioIndex(remote), errors})}`));
      const firstTrace = await traceSince(remote, clicked);
      assert.deepEqual(unexpected(firstTrace), [], `one click needs no second gesture: ${firstTrace}`);
      const started = await earAudioIndex(remote);
      assert.equal(started.count, 1, 'the engine owns exactly one <audio> element');
      assert.match(started.src, /\/api\/ear-monitor\/audio\//, 'the Remote plays a Host-issued ear-monitor URL');
      if (engineName === 'chromium') assert.ok((await remote.evaluate(() => window.__earStarts.length)) >= 1, 'the injected start latency was exercised');
      const clock = await remoteClock(remote);
      const extrap = 20 + clock.rtt / 2;
      const tolerance = {extrap, median: 20 + 15 + extrap, max: 80 + extrap};
      t.diagnostic(`clock rtt ${clock.rtt.toFixed(1)} ms; tolerances ${JSON.stringify(tolerance)}`);

      // 2. Extrapolated position matches the Host's observed position; audible alignment (Chromium AudioContext time).
      await assertAligned('initial', hostPage, remote, engineName, tolerance);

      // 3. Pause: the Remote stops within PAUSE_MS of the Host video pausing and parks at the paused position.
      let since = await now(remote);
      await control(remote, 'toggle-play');
      const hostPause = await firstHostEvent(hostPage, 'pause', since);
      const earPause = await firstEarEvent(remote, 'pause', since, 5000);
      assert.ok(earPause.at - hostPause.at <= PAUSE_MS, `pause reaches the Remote within ${PAUSE_MS} ms (${Math.round(earPause.at - hostPause.at)} ms)`);
      await remote.waitForFunction(() => state.data.player_status?.anchor?.paused === true && state.data.player_status.anchor.play_intent === false, null, {timeout: 5000});
      await waitStatus(remote, 'aligned', 5000);
      const parked = await alignment(hostPage, remote);
      assert.equal(parked.remotePaused, true, 'Remote audio is paused with the Host');
      if (engineName === 'chromium') assert.ok(Math.abs(parked.audible) <= tolerance.max, `paused position matches the Host: ${JSON.stringify(parked)}`);
      assert.deepEqual(unexpected(await traceSince(remote, since)), [], 'pause keeps the ear monitor active');

      // Steps 4–6. WebKit (U10): after a pause, Linux headless WebKit leaves the restarted ear-monitor element at
      // readyState 2 and never fires `playing` (calibration and every W1 run), so the engine stays `aligning`. WebKit
      // asserts propagation at the snapshot/engine level (anchor, source switch, no gesture); Chromium also asserts the
      // audible restart and alignment.
      const audible = engineName === 'chromium';
      if (!audible) t.diagnostic('U10: WebKit steps 4–6 assert anchor/source propagation only; audible restart is Chromium-only');

      // 4. Resume: the Remote follows within the resume limit of the Host video playing, without another gesture.
      since = await now(remote);
      await control(remote, 'toggle-play');
      const hostPlaying = await firstHostEvent(hostPage, 'playing', since);
      if (audible) {
        const earPlaying = await firstEarEvent(remote, 'playing', since, 10000);
        assert.ok(earPlaying.at - hostPlaying.at <= resumeLimit(engineName), `resume reaches the Remote within ${resumeLimit(engineName)} ms (${Math.round(earPlaying.at - hostPlaying.at)} ms)`);
        await assertAligned('resume', hostPage, remote, engineName, tolerance);
      } else {
        await remote.waitForFunction(() => state.data.player_status?.anchor?.paused === false, null, {timeout: 5000});
        const anchorAt = await now(remote);
        assert.ok(anchorAt - hostPlaying.at <= resumeLimit(engineName), `the playing anchor reaches the Remote within ${resumeLimit(engineName)} ms`);
      }
      let statuses = await traceSince(remote, since);
      assert.deepEqual(unexpected(statuses), [], `resume needs no gesture: ${statuses}`);
      if (audible) assert.ok(statuses.includes('aligned'), `resume returns to aligned: ${statuses}`);

      // 5. Seek: the Remote follows the Host to the new position.
      since = await now(remote);
      await control(remote, 'seek-absolute', {target_seconds: 40});
      const seeked = await firstHostEvent(hostPage, 'seeked', since);
      assert.ok(seeked.t >= 39 && seeked.t <= 42, `Host seeked to the target: ${seeked.t}`);
      await remote.waitForFunction(() => state.data.player_status?.anchor?.media_time >= 39, null, {timeout: 5000});
      if (audible) assert.equal((await assertAligned('seek', hostPage, remote, engineName, tolerance)).length, 10);
      else {
        let sample;
        for (let attempt = 0; attempt < 10; attempt++) {
          sample = await alignment(hostPage, remote);
          if (!sample.hostCorrection && !sample.hostSeeking && sample.measured) break;
          await new Promise(resolve => setTimeout(resolve, 300));
        }
        assert.ok(!sample.hostCorrection && sample.measured && Math.abs(sample.residual) <= tolerance.extrap, `the Remote projection follows the seek: ${JSON.stringify(sample)}`);
      }
      statuses = await traceSince(remote, since);
      assert.deepEqual(unexpected(statuses), [], `seek keeps the ear monitor active: ${statuses}`);

      // 6. Song change: same <audio>, new Host-issued source, no gesture, following within SONG_CHANGE_MS of the new song.
      const before = await earAudioIndex(remote);
      const previousItem = await remote.evaluate(() => String(state.data.current_item.id));
      since = await now(remote);
      await remote.evaluate(async () => apiPost('/api/player/next', {playback_generation: state.data.playback_generation}));
      await remote.waitForFunction(previous => String(state.data.current_item?.id) !== previous, previousItem, {timeout: 10000});
      const nextItem = await remote.evaluate(() => String(state.data.current_item.id));
      const newSongPlaying = await firstHostEvent(hostPage, 'playing', since, previousItem);
      const ownsNewSong = src => src.includes(`/${encodeURIComponent(nextItem)}/`) || src.includes(`/${nextItem}/`);
      if (audible) {
        const earNewSong = await firstEarEvent(remote, 'playing', since, 20000, {srcExcludes: `/${previousItem}/`});
        assert.ok(ownsNewSong(earNewSong.src), `new song source: ${earNewSong.src}`);
        assert.ok(earNewSong.at - newSongPlaying.at <= SONG_CHANGE_MS, `song change reaches the Remote within ${SONG_CHANGE_MS} ms (${Math.round(earNewSong.at - newSongPlaying.at)} ms)`);
        await assertAligned('next song', hostPage, remote, engineName, tolerance);
      } else {
        await remote.waitForFunction(item => window.__earAudio.some(node => String(node.currentSrc || node.src).includes(`/${encodeURIComponent(item)}/`)),
          nextItem, {timeout: SONG_CHANGE_MS + 5000});
        assert.ok((await now(remote)) - newSongPlaying.at <= SONG_CHANGE_MS, `the new song source is selected within ${SONG_CHANGE_MS} ms`);
      }
      const afterChange = await earAudioIndex(remote);
      assert.ok(ownsNewSong(afterChange.src), `the Remote plays the new song's Host-issued source: ${afterChange.src}`);
      assert.deepEqual([afterChange.count, afterChange.index], [before.count, before.index], 'the same <audio> element changes source');
      statuses = await traceSince(remote, since);
      assert.deepEqual(unexpected(statuses), [], `song change needs no gesture: ${statuses}`);

      // 7. Host switch off (Q5): the API refuses with ear_monitor_disabled and the Remote reports unavailable, silent.
      const issued = new URL((await earAudioIndex(remote)).src), activeUrl = issued.pathname + issued.search;
      since = await now(remote);
      await host.api('/api/ear-monitor/settings', {enabled: false});
      await waitStatus(remote, 'unavailable', 5000);
      const off = await earAudioIndex(remote);
      assert.ok(off.paused !== false, 'no ear-monitor audio plays while the Host switch is off');
      assert.equal(await remote.evaluate(() => document.getElementById('remote-ear-monitor').hidden), true, 'the Remote entry is withdrawn');
      for (const route of ['/api/ear-monitor/clock', `/api/ear-monitor/tracks?item_id=${encodeURIComponent(nextItem)}`, activeUrl]) {
        const refused = await remote.evaluate(async route => { const response = await fetch(route, {cache: 'no-store'}); let code = null;
          try { code = (await response.json()).code; } catch { /* Non-JSON refusal. */ } return {status: response.status, code}; }, route);
        assert.deepEqual(refused, {status: 403, code: 'ear_monitor_disabled'}, `${route} is refused while off`);
      }
      // Restore the Host switch: the capability returns to the LAN snapshot.
      await host.api('/api/ear-monitor/settings', {enabled: true});
      await remote.waitForFunction(() => state.data.capabilities?.ear_monitor === true, null, {timeout: 5000});

      // 8. A reload restores the enabled preference, lead and track behind exactly one "tap to continue" gesture.
      // Change lead and track through the real controls first, so their persistence is observable.
      await openSheet(remote);
      const leadBefore = (await model(remote)).leadMs;
      await remote.locator('[data-ear-lead-step="50"]').click();
      await remote.waitForFunction(lead => remoteEarMonitorModel.leadMs === lead + 50, leadBefore, {timeout: 5000});
      await remote.waitForFunction(() => remoteEarMonitorModel.tracks.some(track => track.id === 'p2_instrumental'), null, {timeout: 10000});
      await remote.locator('#ear-monitor-track').selectOption('p2_instrumental');
      await remote.waitForFunction(() => remoteEarMonitorModel.selectedTrackId === 'p2_instrumental', null, {timeout: 5000});
      const saved = await model(remote);
      await remote.reload();
      await remote.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
      await remote.locator('#remote-identity-modal').waitFor({state: 'hidden'});
      await pageClock(remote);
      await traceStatus(remote);
      await waitStatus(remote, 'resume_required', 10000);
      await openSheet(remote);
      since = await now(remote);
      await remote.locator('#ear-monitor-resume').click();
      await waitStatus(remote, 'aligned', 10000).catch(async () => assert.fail(`one resume tap did not reach aligned: ${await traceSince(remote, since)}`));
      statuses = await traceSince(remote, since);
      assert.deepEqual(unexpected(statuses), [], `one tap resumes: ${statuses}`);
      const restored = await model(remote);
      assert.deepEqual([restored.enabled, restored.leadMs, restored.selectedTrackId], [true, saved.leadMs, 'p2_instrumental'],
        'enabled, lead and track survive the reload');
      // The Host may version its issued URL with a query (H2: ?v=1); the path identifies the track exactly.
      assert.match(new URL((await earAudioIndex(remote)).src).pathname, /\/p2_instrumental$/, 'the restored track plays');
      await remoteClock(remote);
      await assertAligned('after reload', hostPage, remote, engineName, tolerance);

      assert.deepEqual(hostErrors, []);
      assert.deepEqual(errors, []);
    });
}

// Public (Internet) Remote channel: no anchor, no capability, and no ear-monitor message is accepted (plan §1.2, §1.8).
test('public Remote channel exposes no ear monitor [W1]', {skip: !linux, timeout: 120000}, async () => {
  const host = await startHost();
  const lan = await host.api('/api/state');
  assert.equal(lan.capabilities?.ear_monitor, true, 'contrast: the Host/LAN snapshot advertises the capability');
  const projected = await host.api('/api/internet-remote/state');
  const epoch = 'abcdefghijklmnopqrstuv';
  await host.api('/api/internet-remote/peer/open', {peer_id: 'ear-public', epoch, profile: 'controller'});
  let sequence = 0;
  const dispatch = (kind, body = {}) => host.request('/api/internet-remote/dispatch', {peer_id: 'ear-public', lane: 'control',
    message: JSON.stringify({v: 1, lane: 'control', epoch, seq: ++sequence, id: `123e4567-e89b-42d3-a456-${String(sequence).padStart(12, '0')}`, kind, body})});
  const read = await dispatch('state.get');
  assert.equal(read.status, 200);
  const publicSnapshot = JSON.parse(read.body).data.data;
  for (const [label, value] of [['internet-remote/state', projected], ['dispatch state.get', publicSnapshot]]) {
    assert.equal(value.capabilities?.ear_monitor, undefined, `${label}: no ear-monitor capability`);
    assert.equal(value.player_status?.anchor, undefined, `${label}: no observation anchor`);
    assert.equal(value.ear_monitor, undefined, `${label}: no ear-monitor diagnostics`);
    assert.doesNotMatch(JSON.stringify(value), /ear[-_]monitor|host_mono_ms/, `${label}: no ear-monitor field anywhere`);
  }
  for (const kind of ['ear_monitor.clock', 'ear_monitor.tracks', 'ear_monitor.audio', 'ear-monitor.clock', 'earMonitor.tracks']) {
    const response = await dispatch(kind, {item_id: lan.current_item.id});
    assert.ok(response.status >= 400, `${kind} is not a public message (${response.status})`);
  }
  // Track listings and audio need a device registered in the current LAN session (§1.4); a public peer never is one.
  // (The clock only reads the monotonic time for any authorized LAN device, §1.3.)
  const stranger = new HttpClient(host.base);
  await stranger.request('/remote');
  const tracks = await stranger.request(`/api/ear-monitor/tracks?item_id=${encodeURIComponent(lan.current_item.id)}`);
  assert.equal(tracks.status, 403, `tracks refuses a device outside the session (${tracks.status})`);
});
