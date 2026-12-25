// W1 end-to-end LAN ear monitor against a real Rust Host, the real Host page and a real LAN Remote page running the
// actual static/remote-ear-monitor.js engine (no stubs). Plan §1.2 anchor, §1.3 clock, §1.4 tracks/audio, §1.5
// propagation, §2 browser limits.
//
// Harness (test-only, no product code is changed or rewritten):
// - The Remote's engine-created <audio> is captured through Document.prototype.createElement so its clock can be read.
// - Chromium: every real start of the ear-monitor source is delayed by START_DELAY_MS (injected start latency, §2,
//   plan §4.1 W1): the engine must measure it and still align.
// - D3 device cases additionally delay the real native currentTime setter by 200ms and expose that pending seek.
//   Positions and completion events still come from native media; no synthetic clock or play/seek completion is used.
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
//   is compared directly with the Host's observed position (Host video currentTime). B2: the Host page samples that
//   position together with its calibrated Host-clock instant and the anchor carries the sampling instant, so delivery
//   delay of the status POST no longer shifts the anchor. Sources: Host sampling/calibration (span ≤ 5 ms, calibration
//   RTT ≤ 20 ms) and the Remote clock-sync bound RTT/2; 20 ms is the existing basis (T0 ≈ 6 ms, 3×). Each sample's
//   anchor is matched to its own status POST: sampled when its host_mono_ms equals that POST's sampled_host_mono_ms,
//   otherwise degraded (receipt time). Valid samples must be measured and sampled; degraded ones are counted and must
//   be 0 in normal running. The pre-B2 residual (error + POST delivery delay) is still printed (W1-diag).
//   Scope of the degraded checks: each alignment window (after settling) must contain 0 degraded samples, and the
//   long-pause resume transition must not raise B2's degraded_receipts counter; start-up receipts before the first
//   calibration (observed 1–2 per Host) are reported (W1-b2 timing), not asserted.
// - D3 (user-requested policy): alignment runs on playback events and once on the measured start, then the rate stays
//   1. A steady 20–499ms error must not cause stretching or periodic seeks; only >=500ms permits a logged fallback.
//   Keep the original audible qualification bounds: median |error| ≤ 20 + AudioContext quantum residual 15 + EXTRAP,
//   every sample ≤ 80 + EXTRAP. These are test tolerances, not thresholds for continuous product correction.
//   The new D3 device scenarios additionally require every valid audible sample within ±15ms after each event.
// - Propagation: Remote reaction to a Host pause within 500 ms (plan C1 threshold; T0 pause reports arrive in ≤ 5 ms),
//   to a resume within 500 ms + START_DELAY_MS (T0 resume `playing` reports ≤ 118 ms), and to a song change within
//   3000 ms (T0 report 78 ms, plus the new track catalog and source load).
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync, readFileSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {after, before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root, runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {HttpClient, RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {historySettled} from './remote_history_support.mjs';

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
    // Diagnostics: identify the generated fixture so a run whose Host fails to start can be compared with a good run.
    const bytes = readFileSync(path.join(media, name));
    console.log(`W1-fixture ${name} ${bytes.length} bytes sha1 ${createHash('sha1').update(bytes).digest('hex').slice(0, 12)}`);
  }
}, {timeout: 600000});
after(async () => { for (const close of cleanup.reverse()) await close(); });

// Start-up failure location: every Host start/page open logs its ordinal in this file run and the current scenario.
let hostStarts = 0, scenario = 'file start';
const setScenario = label => { scenario = label; };
async function startHost() {
  hostStarts++;
  console.log(`W1-host start #${hostStarts} (${scenario})`);
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-w1-'));
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), path.join(media, 'video.mp4'),
    path.join(media, 'audio.m4a'), '3'], isolatedEnvironment(home), true);
  cleanup.push(async () => { await host.close(); rmSync(home, {recursive: true, force: true}); });
  return host;
}

// Desktop single-screen Host page: its split player reports the observations the anchor is built from.
async function openHost(t, browser, host, engineName = '') {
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
      if (url.includes('/api/ear-monitor/clock')) {
        const started = performance.now(), probes = window.__clockProbes ||= [];
        const record = outcome => { probes.push({at: started + (window.__monoOffset ?? NaN), ms: performance.now() - started, outcome}); probes.splice(0, probes.length - 64); };
        return originalFetch.apply(this, arguments).then(response => { record(response.status); return response; }, error => { record(error.name); throw error; });
      }
      if (!url.includes('/api/player/status') || init?.method !== 'POST') return originalFetch.apply(this, arguments);
      let body = {}; try { body = JSON.parse(init.body); } catch { /* Not JSON. */ }
      // queued: playback time between capture (current_time) and this send. The Host keeps one pending status while an
      // earlier POST is in flight (sendHostPlayerStatus), so a payload may leave after its capture.
      const video = typeof state === 'undefined' ? null : state.hostPlaybackSession?.video;
      const queued = video && !video.paused && Number.isFinite(body.current_time) ? Math.max(0, (video.currentTime - body.current_time) * 1000) : 0;
      const timing = body.observation_timing ? {status: body.observation_timing.status, at: body.observation_timing.sampled_host_mono_ms,
        rtt: body.observation_timing.rtt_ms, span: body.observation_timing.sample_span_ms, epoch: body.observation_timing.clock_epoch} : null;
      const entry = {seq: body.status_sequence, t: body.current_time, phase: body.observed_phase, intent: body.play_intent, queued, timing, sent: (performance.now() + (window.__monoOffset ?? NaN))};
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
    // The B2 helper invalidates its calibration on focus, pageshow and visibilitychange-to-visible: count them.
    for (const type of ['focus', 'pageshow']) window.addEventListener(type, () => window.__hostEvents.push({type, at: performance.now() + (window.__monoOffset ?? NaN)}));
    document.addEventListener('visibilitychange', () => window.__hostEvents.push({type: `visibility-${document.visibilityState}`, at: performance.now() + (window.__monoOffset ?? NaN)}));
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
  const page = await context.newPage(), errors = [], consoleLog = [];
  pageErrorLists.push(errors);
  page.on('pageerror', error => errors.push(error.message));
  page.on('console', message => { if (['error', 'warning'].includes(message.type())) { consoleLog.push(message.text().slice(0, 200)); consoleLog.splice(0, consoleLog.length - 8); } });
  await page.goto(host.base);
  const started = await page.waitForFunction(() => { const s = state.hostPlaybackSession; return s?.video && !s.video.paused && s.video.currentTime > .3; },
    null, {timeout: 30000}).then(() => true, () => false);
  if (!started) {
    const hostState = await page.evaluate(() => {
      const s = state.hostPlaybackSession;
      return {phase: s?.phase, item: state.data?.current_item?.id, cache: state.data?.current_item?.cache_status, start: state.localPlaybackStartState,
        lastSync: state.localPlayerSyncLastAction, blocked: {audio: Boolean(state.localAudioPlaybackBlocked), video: Boolean(state.localVideoPlaybackBlocked)},
        video: s?.video && {paused: s.video.paused, t: s.video.currentTime, rs: s.video.readyState, error: s.video.error?.code ?? null},
        audio: s?.audio && {paused: s.audio.paused, t: s.audio.currentTime, rs: s.audio.readyState, error: s.audio.error?.code ?? null}};
    });
    // Local WSL runs: a Chromium failure here with sync-startup-failed at audio readyState 1 is upstream U15 (3 s start-up watchdog, no recovery); it stays a failure. Both CI runs passed.
    // The Host's own start-up diagnostics name the exact watchdog/readiness reason.
    const startupEvents = await host.api('/api/diagnostics/native').then(data => (data?.events || []).filter(entry => /start|split|readiness|playback/i.test(JSON.stringify(entry)))
      .slice(-4).map(entry => JSON.stringify(Object.fromEntries(Object.entries(entry).filter(([key]) => !/^(audio|video)_(buffered|network|playback_rate|seeking|ended)|dropped|drift|duration/.test(key)))).slice(0, 900)),
      error => [`diagnostics unavailable: ${error.message}`]);
    const clockSkew = await page.evaluate(() => Math.round(Date.now() - (performance.timeOrigin + performance.now())));
    const evidence = `Host playback did not start within 30 s (host start #${hostStarts}, ${scenario}): ${JSON.stringify(hostState)} wall-vs-monotonic skew ${clockSkew} ms, Host start-up diagnostics ${JSON.stringify(startupEvents)} console: ${JSON.stringify(consoleLog)} pageerrors: ${JSON.stringify(errors)}`;
    console.log(`W1-startup-failed ${engineName} #${hostStarts} (${scenario}): ${JSON.stringify(hostState)} skew ${clockSkew} ms diagnostics ${JSON.stringify(startupEvents)}`);
    u10(engineName, evidence, webkitStartSignature(hostState) && !errors.length && !consoleLog.length);
  }
  console.log(`W1-host page started #${hostStarts} ${engineName} (${scenario}) skew ${await page.evaluate(() => Math.round(Date.now() - (performance.timeOrigin + performance.now())))} ms`);
  await pageClock(page);
  return {page, errors};
}

let remotes = 0;
async function openRemote(t, browser, host, engineName, {seekDelayMs = 0} = {}) {
  const name = `Ear W1 ${++remotes}`;
  await host.api('/api/session-users/add', {name});
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, isMobile: engineName === 'chromium', locale: 'zh-CN'});
  t.after(() => context.close());
  await context.addInitScript(({delay, routeAudioContext, seekDelayMs}) => {
    window.__earAudio = []; window.__earEvents = []; window.__earStarts = []; window.__earSeeks = []; window.__earRates = [];
    const create = Document.prototype.createElement, play = HTMLMediaElement.prototype.play;
    const isEar = element => String(element.currentSrc || element.src).includes('/api/ear-monitor/');
    Document.prototype.createElement = function (tag, ...rest) {
      const element = create.call(this, tag, ...rest);
      if (String(tag).toLowerCase() !== 'audio') return element;
      window.__earAudio.push(element);
      let pendingSeek = 0, seekSerial = 0;
      const seeking = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, 'seeking');
      if (seekDelayMs) Object.defineProperty(element, 'seeking', {configurable: true,
        get() { return Boolean(pendingSeek) || seeking.get.call(this); }});
      element.addEventListener('loadstart', () => { seekSerial++; pendingSeek = 0; });
      // Observe writes while retaining the native media setters and clocks.
      for (const [name, log] of [['currentTime', '__earSeeks'], ['playbackRate', '__earRates']]) {
        const property = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, name);
        Object.defineProperty(element, name, {configurable: true,
          get() { return property.get.call(this); },
          set(value) {
            if (isEar(this)) window[log].push(value);
            if (name === 'currentTime' && seekDelayMs && isEar(this)) {
              // Delay the real native seek, never synthesize a position or a
              // completion event. The engine must wait before measuring it.
              const serial = ++seekSerial; pendingSeek = serial;
              setTimeout(() => {
                if (serial !== seekSerial) return;
                pendingSeek = 0; property.set.call(this, value);
              }, seekDelayMs);
            } else property.set.call(this, value);
          }});
      }
      for (const type of ['pause', 'playing', 'seeked']) element.addEventListener(type, () => {
        if (isEar(element)) window.__earEvents.push({type, at: (performance.now() + (window.__monoOffset ?? NaN)), t: element.currentTime,
          muted: element.muted || element.volume < .01, src: element.currentSrc});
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
  }, {delay: engineName === 'chromium' ? START_DELAY_MS : 0, routeAudioContext: engineName === 'chromium', seekDelayMs});
  const page = await context.newPage(), errors = [];
  pageErrorLists.push(errors);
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
    // Leave the Host's one-second per-device clock window (§1.6, ≤ 10 requests/s) before the engine's own warm-up plus 8-sample
    // synchronisation, so this harness never makes the engine's clock requests fail with 429.
    await new Promise(resolve => setTimeout(resolve, 1100));
    return best;
  });
}

const earAudioIndex = page => page.evaluate(() => {
  const elements = window.__earAudio.filter(element => String(element.currentSrc || element.src).includes('/api/ear-monitor/'));
  return {count: window.__earAudio.length, ear: elements.length, index: window.__earAudio.indexOf(elements[0]),
    src: elements[0]?.currentSrc || '', paused: elements[0]?.paused, muted: elements[0] && (elements[0].muted || elements[0].volume < .01)};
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
    return {at: local + window.__monoOffset, t: element?.currentTime, paused: element?.paused, muted: element && (element.muted || element.volume < .01),
      rate: element?.playbackRate, rates: window.__earRates.slice(), seekWrites: window.__earSeeks.length,
      program: JSON.stringify([state.data.state_epoch, state.data.playback_generation, state.data.current_item?.id, element?.src]),
      diagnostics: remoteEarMonitorController.getState().diagnostics,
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
  const {transport, source} = await host.evaluate(({seq, mono}) => {
    const post = [...window.__statusPosts].reverse().find(entry => entry.seq === seq);
    const value = post ? mono - post.sent + post.queued : NaN;
    // B2: a sampled anchor carries the Host page's calibrated sampling instant from its own POST; anything else is a
    // receipt-time (degraded) anchor.
    // An estimate slightly later than its receipt is stamped with the receipt, within the Host's own budget for the
    // error of the calibration (MAX_FUTURE_MS and MIN_FUTURE_TOLERANCE_MS in native_host/ear_monitor.rs).
    const timing = post?.timing, ahead = timing?.at - mono, budget = Math.min(15, Math.max(5, timing?.rtt / 2 + (timing?.span || 0) / 2 + 1));
    const sampled = timing?.status === 'calibrated' && Number.isFinite(timing.at) && (Math.abs(ahead) < 0.5 || ahead > 0 && ahead <= budget);
    return {transport: Number.isFinite(value) ? value : null, source: post ? (sampled ? 'sampled' : 'receipt') : null};
  }, {seq: r.anchor.seq, mono: r.anchorMono});
  const v = h1.v + (h2.v - h1.v) * (r.at - h1.at) / Math.max(1e-6, h2.at - h1.at);
  const extrap = (r.projection - r.lead - v) * 1000;
  // residual: the Remote's own extrapolation error once the measured transport of the anchor in use is removed.
  // measured: the anchor's own status POST was found and its transport is a finite number. An unmeasured sample has no
  // residual and never counts as valid (it is resampled).
  const measured = Number.isFinite(transport);
  return {extrap, measured, source, residual: measured ? extrap + transport : NaN, audible: (r.t - r.lead - v) * 1000, hostPaused: h1.paused || h2.paused,
    hostSeeking: h1.seeking || h2.seeking, hostCorrection, transport, anchor: r.anchor, avDelay: r.avDelay, phase: r.phase, remotePaused: r.paused, remoteMuted: r.muted,
    rate: r.rate, rates: r.rates, seekWrites: r.seekWrites, program: r.program, diagnostics: r.diagnostics, status: r.status, gap: h2.at - h1.at};
}

// U10 (Playwright WebKit media environment, headless Linux): A/B on the same Host binary showed the WebKit Host page
// failing to start (2/4 with B2, 3/4 with the pre-B2 frontend) and not resuming after a 45 s pause in both arms, while
// Chromium started and resumed 8/8 in both. Only those two observed states are skipped, for WebKit only and only when the
// Host state matches the recorded signature exactly (evidence printed); any other WebKit error, a page/console error, a
// media error code or a blocked play() fails normally, and Chromium never skips.
// - Start-up: phase binding/start pending, or phase failed/start startup-failed; no media error codes; play not blocked.
// - No resume after 45 s: phase and start "starting", Host intends to play, both media unpaused with readyState ≥ 2, no
//   media error codes, and no Host `playing` event.
class U10 extends Error {}
const noMediaError = state => [state?.video, state?.audio].every(media => media && media.error == null);
const webkitStartSignature = state => noMediaError(state) && !state.blocked?.audio && !state.blocked?.video
  && ((state.phase === 'binding' && state.start === 'pending') || (state.phase === 'failed' && state.start === 'startup-failed'));
const webkitResumeSignature = state => noMediaError(state) && state?.phase === 'starting' && state.start === 'starting' && state.shouldPlay === true
  && [state.video, state.audio].every(media => media.paused === false && media.rs >= 2) && !state.events?.includes('playing');
// holdVideoForAudio (registered upstream issue, static/app.js playback session; not changed in next): after a resume the
// split player holds video while WebKit audio stays seeking (app.js audio.seeking → wait-for-audio), with no time limit.
// Seen twice in 9 local WSL W1 passes (WebKit long pause only); reproduced without the B2 helper (pre-B2 status path).
// Skipped for WebKit only on this exact state: phase playing/start established, last sync action wait-for-audio, video
// held for audio and paused, audio unpaused, still seeking, readyState ≥ 2, Host intends to play, no media error codes.
const webkitHoldVideoForAudioSignature = state => noMediaError(state) && state?.phase === 'playing' && state.start === 'established'
  && state.lastSync === 'wait-for-audio' && state.shouldPlay === true && state.heldForAudio === true
  && state.video.paused === true && state.audio.paused === false && state.audioSeeking === true && state.audio.rs >= 2;
// Every Host and Remote page opened by the running test registers its error list; a known-issue skip is allowed only
// while all of them are empty, so a page error or CSP violation anywhere in the test fails it instead of being skipped.
let pageErrorLists = [];
function u10(engineName, message, signatureMatched, label = 'U10 WebKit Host media') {
  const pageErrors = pageErrorLists.flat();
  if (engineName === 'webkit' && signatureMatched && !pageErrors.length) throw new U10(`${label}: ${message}`);
  assert.fail(pageErrors.length ? `${message} page errors: ${JSON.stringify(pageErrors).slice(0, 900)}` : message);
}
const skipOnU10 = body => async t => {
  pageErrorLists = [];
  try { await body(t); } catch (error) { if (error instanceof U10) { t.diagnostic(error.message.slice(0, 900)); t.skip(error.message.slice(0, 200)); return; } throw error; }
};

const median = values => { const sorted = [...values].sort((a, b) => a - b); return sorted[Math.floor(sorted.length / 2)]; };

// Failure diagnostics only. Capture a degraded anchor's Host decision promptly,
// before its next observation overwrites last.
async function hostTimingDiagnostics(page) {
  return page.evaluate(async () => {
    const controller = new AbortController(), timer = setTimeout(() => controller.abort(), 2000);
    try {
      const response = await fetch('/api/diagnostics/native', {cache: 'no-store', signal: controller.signal});
      const payload = await response.json();
      return {httpStatus: response.status, timing: payload.data?.ear_monitor?.timing ?? null};
    } catch (error) { return {error: String(error?.message || error)}; }
    finally { clearTimeout(timer); }
  }).catch(error => ({error: String(error?.message || error)}));
}

// Poll (bounded) until the Remote is audibly aligned, then assert a 10-sample window.
// B2: a valid sample is measured (its anchor's own POST was found) and sampled (the anchor carries the Host page's
// calibrated sampling instant); its projection error is asserted directly. Degraded (receipt-time) anchors are counted
// separately and must not occur in normal running; Host corrections are set aside as before.
async function assertAligned(label, hostPage, remote, engineName, tolerance) {
  const audibleChecked = engineName === 'chromium';
  const valid = entry => entry.measured && entry.source === 'sampled';
  // B2 hint: after (re)calibration the next existing report (≈ 5 s) carries the first sampled anchor.
  const settleBy = Date.now() + 15000, recent = [];
  for (;;) {
    const sample = await alignment(hostPage, remote);
    recent.push(sample);
    const tail = recent.filter(valid).slice(-3);
    const settled = tail.length === 3 && tail.every(entry => !entry.hostPaused && !entry.hostCorrection && !entry.hostSeeking && !entry.remotePaused && !entry.remoteMuted
      && Math.abs(entry.extrap) <= tolerance.extrap && (!audibleChecked || Math.abs(entry.audible) <= tolerance.median)
      && ['aligned', 'aligning'].includes(entry.status));
    if (settled) break;
    if (Date.now() > settleBy) assert.fail(`${label}: Remote did not settle within 15 s: ${JSON.stringify(recent.slice(-4))} host: ${JSON.stringify(await hostPage.evaluate(() => {
      const session = state.hostPlaybackSession;
      return {session: {item: session?.video?.dataset.playerItemId, v: session?.video?.currentTime, a: session?.audio?.currentTime, phase: session?.phase,
        held: Boolean(state.localVideoHeldForAudio)}, reported: (({current_time, item_id, observed_phase, anchor}) => ({current_time, item_id, observed_phase, media: anchor?.media_time, seq: anchor?.status_sequence}))(state.data?.player_status || {}),
        current: state.data?.current_item?.id, generation: state.data?.playback_generation, timing: state.data?.ear_monitor?.timing,
        videos: [...document.querySelectorAll('video')].map(video => ({item: video.dataset.playerItemId, t: video.currentTime, paused: video.paused, session: video === session?.video})),
        posts: window.__statusPosts.slice(-8).map(entry => ({seq: entry.seq, t: entry.t, phase: entry.phase, timing: entry.timing?.status, ms: entry.done ? Math.round(entry.done - entry.sent) : 'pending',
          ago: Math.round(performance.now() + window.__monoOffset - entry.sent)}))};
    }))}, Host timing ${JSON.stringify(await hostTimingDiagnostics(hostPage))}`);
    await new Promise(resolve => setTimeout(resolve, 250));
  }
  const samples = [], excluded = [], degraded = [], unmeasured = [], degradedHostTiming = [];
  for (let attempt = 0; attempt < 30 && samples.length < 10; attempt++) {
    const sample = await alignment(hostPage, remote);
    (sample.hostCorrection || sample.hostSeeking ? excluded : !sample.measured ? unmeasured : sample.source !== 'sampled' ? degraded : samples).push(sample);
    if (degraded.at(-1) === sample && !degradedHostTiming.some(entry => entry.seq === sample.anchor.seq)) {
      degradedHostTiming.push({seq: sample.anchor.seq, ...await hostTimingDiagnostics(hostPage)});
    }
    await new Promise(resolve => setTimeout(resolve, 300));
  }
  const detail = JSON.stringify(samples.map(entry => [Math.round(entry.extrap * 10) / 10, Math.round(entry.residual * 10) / 10,
    Math.round(entry.audible * 10) / 10, entry.status, entry.transport == null ? null : Math.round(entry.transport)]));
  const range = values => values.length ? `${Math.round(Math.min(...values))}..${Math.round(Math.max(...values))}` : '-';
  console.log(`W1-diag ${engineName} ${label}: extrap ${range(samples.map(entry => entry.extrap))} ms, residual ${range(samples.map(entry => entry.residual))} ms, transport ${range(samples.map(entry => entry.transport).filter(Number.isFinite))} ms, audible ${range(samples.map(entry => entry.audible))} ms, corrections ${excluded.length}, degraded ${degraded.length}, unmeasured ${unmeasured.length}`);
  // 30 attempts for 10 valid samples: at most 20 may be set aside.
  assert.ok(excluded.length + degraded.length + unmeasured.length <= 20,
    `${label}: at most 20 of 30 samples set aside (corrections ${excluded.length}, degraded ${degraded.length}, unmeasured ${unmeasured.length}), Host timing decisions ${JSON.stringify(degradedHostTiming)}`);
  if (degraded.length) {
    const statuses = await hostPage.evaluate(seqs => seqs.map(seq => { const post = [...window.__statusPosts].reverse().find(entry => entry.seq === seq);
      return `${seq}:${post?.timing?.status ?? 'none'}${post?.timing?.status === 'calibrated' ? '' : ''}`; }), [...new Set(degraded.map(entry => entry.anchor.seq))]);
    const probes = await hostPage.evaluate(() => { const list = window.__clockProbes || [], ms = list.map(entry => entry.ms).sort((x, y) => x - y);
      return {count: list.length, outcomes: [...new Set(list.map(entry => entry.outcome))], minMs: ms[0], medianMs: ms[Math.floor(ms.length / 2)], maxMs: ms.at(-1),
        within20: ms.filter(value => value <= 20).length,
        invalidations: window.__hostEvents.filter(entry => ['focus', 'pageshow', 'visibility-visible'].includes(entry.type)).length}; });
    assert.fail(`${label}: no degraded (receipt-time) anchors in normal running: ${degraded.length} samples, anchor POST timing ${JSON.stringify(statuses)}, Host /clock probes ${JSON.stringify(probes)}, Host timing decisions ${JSON.stringify(degradedHostTiming)}`);
  }
  assert.equal(samples.length, 10, `${label}: 10 measured sampled anchors outside Host corrections (${excluded.length}) and unmeasured (${unmeasured.length}): ${detail}`);
  assert.ok(samples.every(valid), `${label}: every valid sample is measured and sampled`);
  assert.ok(samples.every(entry => Math.abs(entry.extrap) <= tolerance.extrap),
    `${label}: Remote projection follows the Host observed position within ${tolerance.extrap.toFixed(1)} ms [extrap, residual, audible, status, transport]: ${detail}`);
  assert.ok(samples.every(entry => !entry.remotePaused && !entry.remoteMuted), `${label}: Remote audio keeps playing audibly: ${detail}`);
  assert.ok(samples.every(entry => entry.rate === 1 && entry.rates.length > 0 && entry.rates.every(rate => rate === 1)), `${label}: D3 playbackRate always stays 1`);
  // Equal Host observation sequences delimit an interval without a new Host
  // playback event. Settled audio must not be periodically sought inside it.
  const steadyPairs = samples.slice(1).map((entry, i) => [samples[i], entry]).filter(([a, b]) => a.anchor.seq === b.anchor.seq && a.phase === b.phase
    && a.program === b.program && a.avDelay?.effective_delay_ms === b.avDelay?.effective_delay_ms);
  assert.ok(steadyPairs.length > 0, `${label}: observe at least one interval between Host events`);
  for (const [before, after] of steadyPairs) {
    const recoveries = after.diagnostics.largeRealignments - before.diagnostics.largeRealignments;
    const followups = after.diagnostics.positioningCorrections - before.diagnostics.positioningCorrections;
    if (recoveries) assert.ok(Math.abs(after.diagnostics.lastLargeRealignment.errorMs) >= 500, `${label}: fallback must record >=500ms error`);
    assert.ok(followups <= recoveries, `${label}: every recovery has at most one measured follow-up`);
    assert.equal(after.seekWrites - before.seekWrites, recoveries + followups, `${label}: no periodic seek except a logged >=500ms event and its one verification correction`);
  }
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
  .then(handle => handle.jsonValue(), async () => {
    const hostState = await hostPage.evaluate(since => {
      const session = state.hostPlaybackSession;
      return {phase: session?.phase, start: state.localPlaybackStartState, lastSync: state.localPlayerSyncLastAction, shouldPlay: state.localShouldBePlaying,
        heldForAudio: state.localVideoHeldForAudio === true, audioSeeking: session?.audio?.seeking ?? null,
        video: session?.video && {paused: session.video.paused, t: session.video.currentTime, rs: session.video.readyState, error: session.video.error?.code ?? null},
        audio: session?.audio && {paused: session.audio.paused, t: session.audio.currentTime, rs: session.audio.readyState, error: session.audio.error?.code ?? null},
        events: window.__hostEvents.filter(entry => entry.at >= since).map(entry => entry.type).slice(-12),
        posts: window.__statusPosts.filter(entry => entry.sent >= since).map(entry => `${entry.seq}:${entry.phase}:${entry.timing?.status}`)};
    }, since);
    const error = new assert.AssertionError({message: `no Host ${type} event within 15 s: ${JSON.stringify(hostState)}`});
    error.hostState = hostState;
    throw error;
  });
const firstEarEvent = (remote, type, since, timeout, filter = {}) => remote.waitForFunction(({type, since, filter}) => window.__earEvents.find(entry =>
  entry.type === type && entry.at >= since && (filter.unmuted ? !entry.muted : true) && (!filter.srcExcludes || !entry.src.includes(filter.srcExcludes))),
{type, since, filter}, {timeout}).then(handle => handle.jsonValue(), async () => assert.fail(`no Remote ${type} event within ${timeout} ms: ${JSON.stringify(
  await remote.evaluate(since => {
    const element = window.__earAudio.find(node => String(node.currentSrc || node.src).includes('/api/ear-monitor/'));
    const status = state.data.player_status;
    return {model: remoteEarMonitorModel.status, trace: window.__earTrace.filter(entry => entry.at >= since).map(entry => entry.status),
      anchor: status?.anchor && {paused: status.anchor.paused, intent: status.anchor.play_intent, seq: status.anchor.status_sequence}, phase: status?.observed_phase,
      audio: element && {paused: element.paused, muted: element.muted, volume: element.volume, t: element.currentTime, rs: element.readyState},
      events: window.__earEvents.filter(entry => entry.at >= since).map(entry => entry.type)};
  }, since))}`));
const unexpected = statuses => statuses.filter(status => ['resume_required', 'disconnected', 'unavailable', 'off', 'no_tracks', 'output_unavailable'].includes(status));

for (const engine of [chromium, webkit]) {
  const engineName = engine.name();
  test(`${engineName} LAN ear monitor follows a real Host end to end: one gesture, alignment, pause/resume/seek/next, Host switch off [W1]`,
    {skip: !linux, timeout: 360000}, skipOnU10(async t => {
      setScenario(`${engineName} end-to-end`);
      const host = await startHost();
      const browser = await engine.launch({headless: true});
      t.after(() => browser.close());
      const {page: hostPage, errors: hostErrors} = await openHost(t, browser, host, engineName);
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
          if (!sample.hostCorrection && !sample.hostSeeking && sample.measured && sample.source === 'sampled') break;
          await new Promise(resolve => setTimeout(resolve, 300));
        }
        assert.ok(!sample.hostCorrection && sample.measured && sample.source === 'sampled' && Math.abs(sample.extrap) <= tolerance.extrap, `the Remote projection follows the seek: ${JSON.stringify(sample)}`);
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
      await historySettled(remote);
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
    }));
}

// B2 scenarios: sampled anchors across a long pause, rapid Host-switch toggles, a hidden Host page and a Host restart.
// Host captures that are not calibrated (uncalibrated/sampling_gap/disabled) produce no sampled anchor; they are counted
// per scenario (W1-b2 lines). Every scenario ends in a direct alignment window with 0 degraded anchors.
const hostCaptures = (hostPage, since) => hostPage.evaluate(since => {
  const posts = window.__statusPosts.filter(entry => entry.sent >= since);
  return {posts: posts.length, calibrated: posts.filter(entry => entry.timing?.status === 'calibrated').length,
    phases: posts.map(entry => `${entry.seq}:${entry.phase}${entry.intent ? '+intent' : ''}`),
    other: posts.filter(entry => entry.timing?.status !== 'calibrated').map(entry => `${entry.seq}:${entry.timing?.status ?? 'none'}`),
    epochs: [...new Set(posts.map(entry => entry.timing?.epoch).filter(Boolean))],
    probes: (list => ({count: list.length, outcomes: [...new Set(list.map(entry => entry.outcome))], over20ms: list.filter(entry => entry.ms > 20).length,
      maxMs: Math.round(Math.max(0, ...list.map(entry => entry.ms)))}))((window.__clockProbes || []).filter(entry => entry.at >= since)),
    invalidations: window.__hostEvents.filter(entry => entry.at >= since && ['focus', 'pageshow', 'visibility-visible'].includes(entry.type)).length};
}, since);
const hostTiming = async host => (await host.api('/api/diagnostics/native'))?.ear_monitor?.timing ?? null;
const tolerances = rtt => ({extrap: 20 + rtt / 2, median: 20 + 15 + 20 + rtt / 2, max: 80 + 20 + rtt / 2});
const clockEpoch = page => page.evaluate(async () => (await (await fetch('/api/ear-monitor/clock', {cache: 'no-store'})).json()).data?.clock_epoch);

// D3 device regression: use W1's independent Host-video/Remote-media samples,
// including a real native seek delayed by 200ms. No product clock is replaced.
for (const seekDelayMs of [0, 200]) {
  test(`chromium D3 holds stay silent and event seeks recover with ${seekDelayMs}ms seek latency [W1]`,
    {skip: !linux, timeout: 240000}, async t => {
      setScenario(`chromium D3 seek latency ${seekDelayMs}ms`);
      const host = await startHost(), browser = await chromium.launch({headless: true});
      t.after(() => browser.close());
      const {page: hostPage, errors: hostErrors} = await openHost(t, browser, host, 'chromium');
      const {page: remote, errors} = await openRemote(t, browser, host, 'chromium', {seekDelayMs});
      await openSheet(remote); await remote.locator('#ear-monitor-toggle').click();
      await waitStatus(remote, 'aligned', 10000);
      const tolerance = tolerances((await remoteClock(remote)).rtt);
      const verifyEvent = async label => {
        const samples = await assertAligned(label, hostPage, remote, 'chromium', tolerance);
        const diagnostic = await remote.evaluate(() => remoteEarMonitorController.getState().diagnostics);
        // Keep the event measurements even if the strict independent check
        // fails: seeked-time acceptance can hide the first rendered block.
        console.log(`W1-D3 ${label}: ${JSON.stringify({lastEvent: diagnostic.lastEvent, clock: diagnostic.clock})}`);
        // User decision 2026-11-26: the D3 acceptance is the signed median of
        // the 10 valid independent samples within +-15ms. W1's audible sample
        // carries about +-10ms of currentTime sawtooth noise; each sample still
        // stays within W1's existing per-sample bound (assertAligned, tolerance.max).
        const audible = samples.map(sample => sample.audible), sorted = audible.slice().sort((a, b) => a - b);
        const signedMedian = (sorted[(sorted.length - 1) >> 1] + sorted[sorted.length >> 1]) / 2;
        assert.equal(audible.length, 10);
        assert.ok(Math.abs(signedMedian) <= 15,
          `${label}: signed median of independent audible positions within 15ms: ${signedMedian.toFixed(1)} ${JSON.stringify(audible)}`);
        assert.equal(diagnostic.positioningPending, false);
        assert.equal(diagnostic.lastEvent.result, 'measured');
        assert.ok(diagnostic.events.every(event => event.correctionCount <= 1), 'one verification correction per event');
        assert.ok(diagnostic.clock.active.samples >= 3 && diagnostic.clock.active.rttMs <= 30, 'qualified clock before sound');
        if (seekDelayMs) assert.ok(diagnostic.seekDelayEstimateMs >= 180, 'the native 200ms seek delay is actually measured');
        assert.ok(diagnostic.lastEvent.measurements.every(window => window.elapsedMs >= 500 || window.timeupdates >= 2),
          'each running seek is accepted only after an observed stable window');
      };
      await verifyEvent('D3 initial');
      const initial = await remote.evaluate(() => ({lead: remoteEarMonitorModel.leadMs,
        sampledAt: remoteEarMonitorController.getState().diagnostics.clock.active.sampledAt}));
      if (seekDelayMs === 200) {
        const since = await now(remote), previousSequence = await remote.evaluate(() => state.data.player_status.anchor.status_sequence);
        await control(remote, 'seek-absolute', {target_seconds: 20});
        const landed = await firstHostEvent(hostPage, 'seeked', since);
        assert.ok(landed.t >= 19 && landed.t <= 22, 'Host actually seeks to the requested position');
        await remote.waitForFunction(sequence => {
          const anchor = state.data.player_status?.anchor;
          return anchor?.status_sequence > sequence && anchor.media_time >= 19 && anchor.media_time <= 23;
        }, previousSequence, {timeout: 5000});
        await verifyEvent('D3 200ms event seek');
      } else {
        // Let both the initial estimate and its one wake follow-up age on the
        // real clock; no long sleep or timer-driven product correction.
        await remote.waitForFunction(() => {
          const clock = remoteEarMonitorController.getState().diagnostics.clock;
          return !clock.sampling && performance.now() - Math.max(clock.active.sampledAt, clock.pending?.sampledAt || 0) >= 60100;
        }, null, {timeout: 72000, polling: 250});
      }
      for (const delaySeconds of [3, 1]) {
        await host.api('/api/player/advance-delay', {delay_seconds: delaySeconds});
        await hostPage.waitForFunction(value => state.data.player_settings.song_advance_delay_seconds === value,
          delaySeconds, {timeout: 5000});
        const {item, previousItem} = await hostPage.evaluate(() => ({item: String(state.data.playlist[0].id), previousItem: String(state.data.current_item.id)}));
        await remote.evaluate(({item, seconds}) => {
          window.__holdSamples = []; window.__holdWatchStop = false;
          const deadline = performance.now() + seconds * 1000 + 10000;
          const sample = () => {
            if (window.__holdWatchStop || performance.now() >= deadline) return;
            const anchor = state.data.player_status?.anchor;
            const element = window.__earAudio.find(node => String(node.currentSrc || node.src).includes(`/${encodeURIComponent(item)}/`));
            if (String(state.data.current_item?.id) === item && anchor?.transition_hold === true && element?.readyState >= 1) {
              window.__holdSamples.push({at: performance.now() + window.__monoOffset, paused: element.paused, muted: element.muted,
                position: element.currentTime, rate: element.playbackRate});
            }
            requestAnimationFrame(sample);
          };
          sample();
        }, {item, seconds: delaySeconds});
        const since = await now(remote);
        await hostPage.evaluate(() => advanceLocalPlayerNow());
        const started = await firstHostEvent(hostPage, 'playing', since, previousItem);
        assert.equal(started.item, item, 'observe actual new Host source start');
        const held = await remote.evaluate(() => { window.__holdWatchStop = true; return window.__holdSamples; });
        const beforeStart = held.filter(sample => sample.at < started.at);
        assert.ok(beforeStart.length >= 3, `${delaySeconds}s hold must be observed before actual playback: ${JSON.stringify(held)}`);
        assert.ok(beforeStart.at(-1).at - beforeStart[0].at >= 200, 'check a sustained hold, not one frame');
        assert.ok(beforeStart.every(sample => sample.paused && sample.muted && sample.rate === 1),
          `${delaySeconds}s hold never plays early: ${JSON.stringify(beforeStart)}`);
        await verifyEvent(`D3 ${delaySeconds}s hold, seek latency ${seekDelayMs}ms`);
        const state = await remote.evaluate(() => remoteEarMonitorController.getState());
        assert.equal(state.leadMs, initial.lead, 'the same fixed headphone lead applies to every song');
        if (seekDelayMs === 0 && delaySeconds === 3) {
          assert.ok(state.diagnostics.clock.active.sampledAt > initial.sampledAt, 'real aged-song path must acquire a fresh estimate');
          assert.ok(['transition_hold', 'start_stale'].includes(state.diagnostics.clock.active.reason));
        }
      }
      assert.deepEqual(hostErrors, []); assert.deepEqual(errors, []);
    });
}

for (const engine of [chromium, webkit]) {
  const engineName = engine.name();
  test(`${engineName} B2 sampled anchors after a long pause, Host-switch toggles, a hidden Host page and a Host restart [W1]`,
    {skip: !linux, timeout: 480000}, skipOnU10(async t => {
      const browser = await engine.launch({headless: true});
      t.after(() => browser.close());
      const audible = engineName === 'chromium';
      setScenario(`${engineName} B2 scenarios: start`);
      let host = await startHost();
      let {page: hostPage, errors: hostErrors} = await openHost(t, browser, host, engineName);
      let {page: remote, errors} = await openRemote(t, browser, host, engineName);
      await openSheet(remote);
      await remote.locator('#ear-monitor-toggle').click();
      await waitStatus(remote, 'aligned', 10000);
      let tolerance = tolerances((await remoteClock(remote)).rtt);
      await assertAligned('b2 start', hostPage, remote, engineName, tolerance);

      setScenario(`${engineName} B2 scenarios: long pause`);
      // 1. Pause longer than the 10 s lease + 30 s calibration age (M1), then resume: an anchor for the playing state
      // must reach the Remote within 500 ms of the Host video playing (plan C1), without another gesture.
      let since = await now(remote);
      await control(remote, 'toggle-play');
      await firstHostEvent(hostPage, 'pause', since);
      await remote.waitForFunction(() => state.data.player_status?.anchor?.paused === true, null, {timeout: 5000});
      // The scenario needs real elapsed time; nothing else is awaited here.
      await new Promise(resolve => setTimeout(resolve, 45000));
      const pausedSeq = await remote.evaluate(() => state.data.player_status?.anchor?.status_sequence);
      const degradedBefore = (await hostTiming(host))?.degraded_receipts;
      since = await now(remote);
      await control(remote, 'toggle-play');
      const resumed = await firstHostEvent(hostPage, 'playing', since).catch(error =>
        webkitHoldVideoForAudioSignature(error.hostState) && !hostErrors.length
          ? u10(engineName, `Host did not resume after a 45 s pause: ${error.message}`, true, 'Upstream holdVideoForAudio (WebKit)')
          : u10(engineName, `Host did not resume after a 45 s pause: ${error.message}`, webkitResumeSignature(error.hostState) && !hostErrors.length));
      const resumeAnchor = await remote.waitForFunction(seq => { const anchor = state.data.player_status?.anchor;
        return anchor && anchor.status_sequence > seq && (anchor.paused === false || anchor.play_intent === true)
          && {seq: anchor.status_sequence, mono: anchor.host_mono_ms, paused: anchor.paused, at: performance.now() + window.__monoOffset}; }, pausedSeq, {timeout: 5000})
        .then(handle => handle.jsonValue(), async () => assert.fail(`no resume anchor after a 45 s pause: ${JSON.stringify(await hostCaptures(hostPage, since))}`));
      const anchorAt = resumeAnchor.at;
      // The first resume anchor must be matched to its own POST, measured and sampled (not a receipt-time anchor).
      const resumePost = await hostPage.evaluate(({seq, mono}) => { const post = [...window.__statusPosts].reverse().find(entry => entry.seq === seq);
        const transport = post ? mono - post.sent + post.queued : NaN;
        return {found: Boolean(post), measured: Number.isFinite(transport), sampled: post?.timing?.status === 'calibrated' && Number.isFinite(post.timing.at) && Math.abs(mono - post.timing.at) < 0.5,
          timing: post?.timing?.status ?? null}; }, resumeAnchor);
      assert.deepEqual([resumePost.found, resumePost.measured, resumePost.sampled], [true, true, true], `the first resume anchor is measured and sampled: ${JSON.stringify({resumeAnchor, resumePost})}`);
      const firstAnchor = {anchor: {paused: resumeAnchor.paused}, source: 'sampled'};
      await remote.waitForFunction(() => state.data.player_status?.anchor?.paused === false, null, {timeout: 15000})
        .catch(async () => assert.fail(`no playing anchor within 15 s of resuming: ${JSON.stringify(await hostCaptures(hostPage, since))}`));
      const playingAt = await now(remote);
      const pauseCaptures = await hostCaptures(hostPage, since);
      console.log(`W1-b2 ${engineName} long pause: resume anchor ${Math.round(anchorAt - resumed.at)} ms (${firstAnchor.anchor.paused ? 'paused+intent' : 'playing'}, ${firstAnchor.source}), playing anchor ${Math.round(playingAt - resumed.at)} ms after Host playing, captures ${JSON.stringify(pauseCaptures)}`);
      assert.ok(anchorAt - resumed.at <= 500, `a resume anchor reaches the Remote within 500 ms (${Math.round(anchorAt - resumed.at)} ms)`);
      // Recovery transition: B2's own counter must not record a degraded (receipt-time) anchor while resuming.
      const degradedAfter = (await hostTiming(host))?.degraded_receipts;
      assert.equal(degradedAfter, degradedBefore, `no degraded receipt anchors across the resume transition (${degradedBefore} → ${degradedAfter})`);
      if (audible) {
        const earPlaying = await firstEarEvent(remote, 'playing', since, 10000);
        assert.ok(earPlaying.at - resumed.at <= resumeLimit(engineName), `Remote audio resumes within ${resumeLimit(engineName)} ms (${Math.round(earPlaying.at - resumed.at)} ms)`);
      }
      assert.deepEqual(unexpected(await traceSince(remote, since)), [], 'the long pause needs no gesture');
      await assertAligned('after long pause', hostPage, remote, engineName, tolerance);

      setScenario(`${engineName} B2 scenarios: switch toggles`);
      // 2. Rapid Host-switch toggles ending on: the Remote recovers without a gesture and anchors are sampled again.
      for (const enabled of [false, true, false, true]) {
        await host.api('/api/ear-monitor/settings', {enabled});
        await new Promise(resolve => setTimeout(resolve, 300));
      }
      since = await now(remote);
      await remote.waitForFunction(() => state.data.capabilities?.ear_monitor === true, null, {timeout: 5000});
      await waitStatus(remote, 'aligned', 15000);
      assert.deepEqual((await traceSince(remote, since)).filter(status => status === 'resume_required'), [], 'Host-switch toggles need no gesture');
      await assertAligned('after Host-switch toggles', hostPage, remote, engineName, tolerance);
      console.log(`W1-b2 ${engineName} switch toggles: captures ${JSON.stringify(await hostCaptures(hostPage, since))}`);

      setScenario(`${engineName} B2 scenarios: hidden Host page`);
      // 3. Host page hidden, then visible: the helper invalidates and recalibrates on visibilitychange (emulated through
      // document.hidden/visibilityState, the signals the helper and app.js read).
      await hostPage.evaluate(() => {
        Object.defineProperty(document, 'hidden', {configurable: true, get: () => true});
        Object.defineProperty(document, 'visibilityState', {configurable: true, get: () => 'hidden'});
        document.dispatchEvent(new Event('visibilitychange'));
      });
      await new Promise(resolve => setTimeout(resolve, 3000));
      since = await now(remote);
      await hostPage.evaluate(() => {
        delete document.hidden; delete document.visibilityState;
        document.dispatchEvent(new Event('visibilitychange'));
      });
      await assertAligned('after hidden Host page', hostPage, remote, engineName, tolerance);
      console.log(`W1-b2 ${engineName} hidden page: captures ${JSON.stringify(await hostCaptures(hostPage, since))}`);
      assert.deepEqual(hostErrors, []);
      assert.deepEqual(errors, []);
      console.log(`W1-b2 ${engineName} Host timing before restart: ${JSON.stringify(await hostTiming(host))}`);

      setScenario(`${engineName} B2 scenarios: Host restart`);
      // 4. Host restart: a new process has a new clock epoch. The open Remote reports the loss; pages on the restarted
      // Host calibrate against the new epoch and align again. (The alpha Host binds a fresh port, so the old pages cannot
      // follow; the desktop Host keeps its port.)
      const epochBefore = await clockEpoch(remote);
      await host.close();
      await remote.waitForFunction(() => ['disconnected', 'unavailable'].includes(remoteEarMonitorModel.status), null, {timeout: 15000});
      host = await startHost();
      ({page: hostPage, errors: hostErrors} = await openHost(t, browser, host, engineName));
      ({page: remote, errors} = await openRemote(t, browser, host, engineName));
      const epochAfter = await clockEpoch(remote);
      assert.ok(epochBefore && epochAfter && epochAfter !== epochBefore, 'a restarted Host has a new clock epoch');
      await openSheet(remote);
      since = await now(remote);
      await remote.locator('#ear-monitor-toggle').click();
      await waitStatus(remote, 'aligned', 10000);
      tolerance = tolerances((await remoteClock(remote)).rtt);
      await assertAligned('after Host restart', hostPage, remote, engineName, tolerance);
      const restartCaptures = await hostCaptures(hostPage, since);
      assert.deepEqual(restartCaptures.epochs, [epochAfter], 'the restarted Host page samples only against the new epoch');
      console.log(`W1-b2 ${engineName} Host restart: captures ${JSON.stringify(restartCaptures)} timing ${JSON.stringify(await hostTiming(host))}`);
      assert.deepEqual(hostErrors, []);
      assert.deepEqual(errors, []);
    }));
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
