// W2 (ear-monitor plan §4.1, §1.10): LAN ear-monitor transcoding end to end with the real native Host and the real
// libav companion. A FLAC 24/96 cache track goes preparing → transcoded (AAC-LC 48 kHz stereo, faststart, encoder
// priming declared by the MP4 edit list); an ordinary AAC-LC track is served as the original; without a companion the
// FLAC track falls back to the original file (`original_fallback`, `ear_transcode_unavailable`). The preparing contract
// (409 + retry_after_ms) is checked inside a held window: an active cast session to a local DLNA renderer owns playback,
// so the ear worker yields and no conversion can start until the test disconnects.
// Alignment uses band-limited pulse markers and a PCM WAV reference (no codec priming), compared marker by marker.
// (a) In Chromium and WebKit the engine's own decoder (decodeAudioData) must place every marker of the transcoded track
// within 1 ms of the reference (untrimmed 1024-sample priming would show +21.3 ms) and within 5 ms of the AAC song.
// (b) Media-element playback through MediaElementAudioSourceNode → AudioWorklet, mapped to currentTime: in Chromium every
// transcoded marker must be within 5 ms of the reference and of the AAC song. Playwright WebKit on Linux renders the
// audio but its currentTime does not follow the render clock: there every marker must play at its content spacing, and
// element-time alignment is reported as unverified (left to physical-device evidence).
// Fixtures are generated per run and never committed: Node writes the PCM; the FFmpeg CLI (a test-only fixture tool,
// installed by apt in the Linux desktop-checks and frontend CI jobs and already used by native_output_browser in the
// same companion step) encodes the native FLAC and the AAC control. media-libav/fixture_audio.mjs cannot serve here:
// it writes only raw FLAC of at most 4 s with fixed markers, and the AAC control must come from an encoder independent
// of the companion under test. A missing companion or FFmpeg fails; there is no optional skip.
import assert from 'node:assert/strict';
import test, {after, before} from 'node:test';
import {createHash} from 'node:crypto';
import http from 'node:http';
import {mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync} from 'node:fs';
import {networkInterfaces, tmpdir} from 'node:os';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {root, runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';

const linux = process.platform === 'linux';
// Separated, aperiodic, band-limited bursts (Gaussian σ = 10 ms) with three carrier frequencies.
const PULSES = [1.00, 2.37, 3.81, 5.12, 6.58, 8.03];
const FREQUENCIES = [731, 1350, 1969];
const SOURCE_SECONDS = 60, REFERENCE_SECONDS = 12, PLAY_SECONDS = 9.5;
// Decoded sample positions are exact; 48 samples (1 ms) matches the native companion gate (media-libav/EAR_AUDIO.md).
const PRIMING_TOLERANCE_S = 0.005, CLASS_DIFFERENCE_S = 0.005, DECODED_TOLERANCE_S = 0.001, MIN_CORRELATION = 0.9;
const cleanup = [];
let alpha, fixtures, flacTrack, aacTrack, referenceWav, video;

const burst = (k, t) => { const x = t - PULSES[k]; return 0.35 * Math.exp(-x * x / 0.0002) * Math.sin(2 * Math.PI * FREQUENCIES[k % 3] * x); };
const signal = t => PULSES.reduce((sum, center, k) => Math.abs(t - center) < 0.08 ? sum + burst(k, t) : sum, 0);

// Stereo PCM WAV with the same pulse signal on both channels (16- or 24-bit).
function wav(rate, bits, seconds) {
  const width = bits / 8, frames = Math.round(rate * seconds), bytes = frames * 2 * width, out = Buffer.alloc(44 + bytes);
  out.write('RIFF'); out.writeUInt32LE(36 + bytes, 4); out.write('WAVEfmt ', 8); out.writeUInt32LE(16, 16); out.writeUInt16LE(1, 20);
  out.writeUInt16LE(2, 22); out.writeUInt32LE(rate, 24); out.writeUInt32LE(rate * 2 * width, 28); out.writeUInt16LE(2 * width, 32);
  out.writeUInt16LE(bits, 34); out.write('data', 36); out.writeUInt32LE(bytes, 40);
  const scale = 2 ** (bits - 1) - 1;
  for (let n = 0; n < frames; n++) {
    const value = Math.round(signal(n / rate) * scale);
    out.writeIntLE(value, 44 + n * 2 * width, width); out.writeIntLE(value, 44 + (n * 2 + 1) * width, width);
  }
  return out;
}

const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const FFMPEG = process.env.BILIKARA_TEST_FIXTURE_FFMPEG || 'ffmpeg';
const ffmpeg = (args, label) => runNative(FFMPEG,
  ['-hide_banner', '-loglevel', 'error', '-y', ...args], process.env, 120000).then(result => assert.equal(result.status, 0, `${label}: ${result.stderr}`));

before(async () => {
  if (!linux) return;
  const probe = await runNative(FFMPEG, ['-hide_banner', '-version'], process.env, 30000).catch(error => ({status: null, stderr: error.message}));
  assert.equal(probe.status, 0, `the FFmpeg CLI (${FFMPEG}) is required to generate the W2 fixtures; CI installs it with apt: ${probe.stderr}`);
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  fixtures = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-w2-'));
  cleanup.push(() => rmSync(fixtures, {recursive: true, force: true}));
  const source96 = path.join(fixtures, 'source-96k.wav'), source48 = path.join(fixtures, 'source-48k.wav');
  writeFileSync(source96, wav(96000, 24, SOURCE_SECONDS));
  writeFileSync(source48, wav(48000, 16, SOURCE_SECONDS));
  flacTrack = path.join(fixtures, 'flac-24-96.flac'); aacTrack = path.join(fixtures, 'aac-lc-48.m4a');
  const exact = ['-map_metadata', '-1', '-fflags', '+bitexact', '-flags:a', '+bitexact'];
  // Hi-Res lossless 24-bit/96 kHz stereo as the native cache publishes it: Bilibili's FLAC-in-MP4 is normalized to a
  // native FLAC artifact (media_backend::normalize_flac_mp4), which the Host also reads without a companion.
  await ffmpeg(['-i', source96, '-c:a', 'flac', '-sample_fmt', 's32', ...exact, '-f', 'flac', flacTrack], 'FLAC 24/96');
  // An ordinary AAC-LC 48 kHz stereo song (not transcoded): FFmpeg's encoder declares its own priming by edit list.
  await ffmpeg(['-i', source48, '-c:a', 'aac', '-b:a', '192k', '-ar', '48000', '-ac', '2', ...exact, '-movflags', '+faststart', '-f', 'mp4', aacTrack], 'AAC-LC control');
  rmSync(source96); rmSync(source48);
  referenceWav = wav(48000, 16, REFERENCE_SECONDS);
  // A video as long as the audio, as the cast pipeline that holds the preparing window needs a complete song.
  video = path.join(fixtures, 'video.mp4');
  await ffmpeg(['-stream_loop', '-1', '-i', path.join(root, 'tests/fixtures/bbdown/video-reordered-start.mp4'), '-t', String(SOURCE_SECONDS),
    '-c', 'copy', ...exact, '-movflags', '+faststart', '-f', 'mp4', video], 'looped video');
  for (const file of [flacTrack, aacTrack]) console.log(`W2-fixture ${path.basename(file)} ${statSync(file).size} bytes sha256 ${sha256(readFileSync(file)).slice(0, 12)}`);
}, {timeout: 600000});
after(async () => { for (const close of cleanup.reverse()) await close(); });

function requireCompanion() {
  const companion = process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion && path.isAbsolute(companion) && statSync(companion, {throwIfNoEntry: false})?.isFile(),
    'BILIKARA_TEST_LIBAV_COMPANION must name an existing absolute native companion file');
  return companion;
}

// One Host per audio kind: the fixture harness caches the same audio for each queued song and variant.
async function startHost(audio, companion) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-w2-host-'));
  const env = isolatedEnvironment(home);
  delete env.BILIKARA_LIBAV_COMPANION;
  if (companion) env.BILIKARA_TEST_NATIVE_ALPHA_COMPANION = companion;
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), video, audio, '2'], env, true);
  // Keep the Host's stderr tail and exit status for failure messages (a Remote that goes offline names the cause).
  host.w2Stderr = ''; host.w2Panics = [];
  host.process.stderr.on('data', data => {
    const text = data.toString();
    host.w2Stderr = (host.w2Stderr + text).slice(-1500); host.w2StderrFull = ((host.w2StderrFull ?? '') + text).slice(-20000);
    for (const line of text.split('\n')) if (/panic|thread '|fatal|listener|accept/i.test(line)) host.w2Panics.push(line.slice(0, 300));
  });
  host.w2Status = () => ({base: host.base, exit: host.process.exitCode, signal: host.process.signalCode, panics: host.w2Panics.slice(-8), stderr: host.w2Stderr,
    listenerLostAt: host.w2LostAt ?? null, processAtLoss: host.w2Proc ?? null});
  // Record when the Host stops accepting connections (a listener can retire while the process stays alive), with a
  // /proc snapshot of its threads (name, state, current syscall: 0 = read) and stdin flags at that moment.
  const started = Date.now();
  const snapshot = () => {
    const pid = host.process.pid, read = file => { try { return readFileSync(file, 'utf8').trim(); } catch { return null; } };
    let tasks = [];
    try { tasks = readdirSync(`/proc/${pid}/task`); } catch { /* process gone */ }
    return {stdin: read(`/proc/${pid}/fdinfo/0`)?.replace(/\s+/g, ' '), threads: tasks.map(tid => {
      const stat = read(`/proc/${pid}/task/${tid}/stat`) ?? '';
      return `${read(`/proc/${pid}/task/${tid}/comm`)}:${stat.slice(stat.lastIndexOf(')') + 2, stat.lastIndexOf(')') + 3)}:${read(`/proc/${pid}/task/${tid}/syscall`)?.split(' ')[0]}`;
    })};
  };
  const health = setInterval(() => host.request('/api/health').catch(error => {
    if (error.code === 'ECONNREFUSED' && host.w2LostAt === undefined) { host.w2LostAt = Date.now() - started; host.w2Proc = snapshot(); } }), 200);
  host.w2Started = started;
  cleanup.push(() => clearInterval(health));
  cleanup.push(async () => { await host.close(); rmSync(home, {recursive: true, force: true}); });
  return host;
}

let remotes = 0;
async function openRemote(t, browser, host, engineName) {
  const name = `Ear W2 ${++remotes}`;
  await host.api('/api/session-users/add', {name});
  const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, isMobile: engineName === 'chromium', locale: 'zh-CN'});
  t.after(() => context.close());
  // No Host cookies: the Remote registers as its own LAN device (ear routes refuse the Host identity).
  const page = await context.newPage(), errors = [], consoleLog = [];
  page.on('pageerror', error => errors.push(`${error.name}: ${error.message}`));
  page.on('requestfailed', request => { consoleLog.push(`requestfailed ${request.method()} ${request.url()} ${request.failure()?.errorText}`); consoleLog.splice(0, consoleLog.length - 12); });
  // Timestamped request log (ms since this Host started) for failure messages.
  const requests = [];
  const note = (request, outcome) => { const url = new URL(request.url());
    requests.push(`${Date.now() - host.w2Started} ${request.method()} ${url.pathname}${url.search} ${outcome}`); requests.splice(0, requests.length - 40); };
  page.on('requestfinished', async request => note(request, (await request.response())?.status() ?? '?'));
  page.on('requestfailed', request => note(request, `failed:${request.failure()?.errorText}`));
  page.w2Requests = requests;
  page.on('console', message => {
    if (message.type() === 'error' && /Content Security Policy/i.test(message.text())) errors.push(message.text());
    if (['error', 'warning'].includes(message.type())) { consoleLog.push(message.text().slice(0, 200)); consoleLog.splice(0, consoleLog.length - 12); }
  });
  page.w2Console = consoleLog;
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
  await page.evaluate(async name => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name, claim: true})), name);
  await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  await page.waitForFunction(() => typeof remoteEarMonitorModel !== 'undefined');
  await page.evaluate(() => {
    window.__earTrace = [];
    let last = '';
    setInterval(() => { const status = remoteEarMonitorModel.status; if (status !== last) { last = status; window.__earTrace.push(status); } }, 10);
  });
  return {page, errors};
}

// A separate script-free page on the Host origin plays the measured sources. It shares the Remote's device cookie (ear
// routes authorize that device), has no application scripts competing with the audio graph and no CSP, so the capture
// worklet loads from a blob: URL. The Remote page itself keeps the product CSP and its page-error checks.
// Serve the PCM reference over HTTP. WebKit's media process can read the
// byte ranges directly, without retaining a page-owned Blob URL across captures.
// The page that plays it comes from the same server: WebKit silences a foreign
// source for good when the graph asks before the CORS answer has been read.
async function openReference(t, browser) {
  const server = http.createServer((req, res) => {
    if (req.url === '/') return res.writeHead(200, {'Content-Type': 'text/html'}).end('<!doctype html><title>W2 reference</title><p>reference</p>');
    const total = referenceWav.length;
    const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range || '');
    const start = range ? Number(range[1]) : 0;
    const end = range?.[2] ? Math.min(Number(range[2]), total - 1) : total - 1;
    res.setHeader('Accept-Ranges', 'bytes');
    if (start > end) {
      res.writeHead(416, {'Content-Range': `bytes */${total}`});
      return res.end();
    }
    if (range) res.setHeader('Content-Range', `bytes ${start}-${end}/${total}`);
    res.writeHead(range ? 206 : 200, {'Content-Type': 'audio/wav', 'Content-Length': end - start + 1});
    res.end(req.method === 'HEAD' ? undefined : referenceWav.subarray(start, end + 1));
  });
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => {
    server.close(resolve);
    server.closeAllConnections();
  }));
  const context = await browser.newContext({viewport: {width: 390, height: 844}});
  t.after(() => context.close());
  const page = await context.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.locator('p').click(); // user activation for media playback in every engine
  return page;
}

async function openMeter(t, browser, remote, host) {
  const context = await browser.newContext({viewport: {width: 390, height: 844}});
  t.after(() => context.close());
  await context.addCookies(await remote.context().cookies());
  await context.route(`${host.base}/__w2/meter`, route => route.fulfill({status: 200, contentType: 'text/html', body: '<!doctype html><title>W2 meter</title><p>meter</p>'}));
  await context.route(`${host.base}/__w2/reference.wav`, route => route.fulfill({status: 200, contentType: 'audio/wav', body: referenceWav}));
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(`${error.name}: ${error.message}`));
  await page.goto(`${host.base}/__w2/meter`);
  await page.locator('p').click(); // user activation for media playback in every engine
  return {page, errors};
}

async function setEngine(page, enabled) {
  await page.evaluate(() => {
    const open = document.querySelector('.playback-sheet-body:not([inert])')?.getClientRects().length > 0;
    if (!open && !openPlaybackSheet({animate: false})) throw Error('playback sheet unavailable');
  });
  await page.locator('#remote-ear-monitor').waitFor({state: 'visible'});
  if (await page.evaluate(() => remoteEarMonitorModel.enabled) !== enabled) await page.locator('#ear-monitor-toggle').click();
  await page.waitForFunction(enabled => remoteEarMonitorModel.enabled === enabled, enabled, {timeout: 5000});
}

// Wait until the Remote engine's selected track has the expected state/delivery; on failure report its status trace,
// published model, the Remote connection phase and recent console messages.
async function waitEngineTrack(page, host, expected, timeout) {
  await page.waitForFunction(expected => {
    const model = remoteEarMonitorModel.getState?.() ?? remoteEarMonitorModel;
    const track = model.tracks?.find(entry => entry.id === model.selectedTrackId);
    return Boolean(track) && Object.entries(expected).every(([key, value]) => track[key] === value);
  }, expected, {timeout}).catch(async () => (console.log(`W2-host-stderr ${host.base}: ${JSON.stringify(host.w2StderrFull ?? '')}`), assert.fail(`engine did not reach ${JSON.stringify(expected)} within ${timeout} ms: ${JSON.stringify({
    ...await page.evaluate(() => ({trace: window.__earTrace, model: remoteEarMonitorModel, phase: state.remoteConnectionPhase})),
    console: page.w2Console, host: host.w2Status(), requests: page.w2Requests,
    nodeHealth: await host.request('/api/health').then(response => response.status, error => error.code || error.message)})}`)));
}

const currentItem = body => body?.data?.items?.find(item => item.role === 'current');
async function tracks(page, query = '') {
  return page.evaluate(async query => { const response = await fetch(`/api/ear-monitor/tracks${query}`, {cache: 'no-store'});
    return {status: response.status, body: await response.json()}; }, query);
}
async function trackState(page, variant) {
  const response = await tracks(page, `?want=${encodeURIComponent(variant)}`);
  assert.equal(response.status, 200, JSON.stringify(response.body));
  const item = currentItem(response.body);
  return {item, track: item?.tracks?.find(entry => entry.id === variant)};
}
async function waitTrack(page, variant, predicate, label, timeout = 30000) {
  const deadline = Date.now() + timeout;
  let last;
  while (Date.now() < deadline) {
    last = await trackState(page, variant);
    if (last.track && predicate(last.track)) return last;
    await new Promise(resolve => setTimeout(resolve, 250));
  }
  assert.fail(`${label} within ${timeout} ms: ${JSON.stringify(last?.track)}`);
}

// Fetch inside the page (device cookie, LAN identity). Returns status, selected headers, digest and optional bytes.
async function fetchMedia(page, url, {range, bytes = false} = {}) {
  const result = await page.evaluate(async ({url, range, bytes}) => {
    const response = await fetch(url, {cache: 'no-store', headers: range ? {Range: range} : {}});
    const buffer = await response.arrayBuffer(), view = new Uint8Array(buffer);
    const digest = [...new Uint8Array(await crypto.subtle.digest('SHA-256', buffer))].map(byte => byte.toString(16).padStart(2, '0')).join('');
    let body = null;
    if (response.headers.get('content-type')?.includes('json')) body = JSON.parse(new TextDecoder().decode(view));
    let base64 = null;
    if (bytes) { let text = ''; for (let i = 0; i < view.length; i += 0x8000) text += String.fromCharCode(...view.subarray(i, i + 0x8000)); base64 = btoa(text); }
    return {status: response.status, cacheControl: response.headers.get('cache-control'), contentType: response.headers.get('content-type'),
      contentRange: response.headers.get('content-range'), length: view.length, digest, body, base64};
  }, {url, range, bytes});
  return {...result, buffer: result.base64 ? Buffer.from(result.base64, 'base64') : null};
}

// Minimal ISO BMFF reader for the movie/media timescales and the audio edit list.
function mp4Timing(buffer) {
  const found = {};
  const walk = (start, end) => {
    for (let offset = start; offset + 8 <= end;) {
      let size = buffer.readUInt32BE(offset), header = 8;
      const type = buffer.toString('latin1', offset + 4, offset + 8);
      if (size === 1) { size = Number(buffer.readBigUInt64BE(offset + 8)); header = 16; } else if (size === 0) size = end - offset;
      if (size < header || offset + size > end) break;
      const body = offset + header, version = buffer[body];
      if (['moov', 'trak', 'mdia', 'edts'].includes(type)) walk(body, offset + size);
      if (type === 'mvhd') found.movieTimescale = buffer.readUInt32BE(body + (version === 1 ? 20 : 12));
      if (type === 'mdhd') found.mediaTimescale = buffer.readUInt32BE(body + (version === 1 ? 20 : 12));
      if (type === 'elst') {
        const count = buffer.readUInt32BE(body + 4);
        found.edits = Array.from({length: count}, (_, i) => version === 1
          ? {duration: Number(buffer.readBigUInt64BE(body + 8 + i * 20)), mediaTime: Number(buffer.readBigInt64BE(body + 16 + i * 20))}
          : {duration: buffer.readUInt32BE(body + 8 + i * 12), mediaTime: buffer.readInt32BE(body + 12 + i * 12)});
      }
      offset += size;
    }
  };
  walk(0, buffer.length);
  return found;
}

// Audio-thread capture (no main-thread buffer drops): channel 0 of everything the graph renders, stamped by the first
// render frame. Loaded from a blob: URL on the meter page.
const CAPTURE_WORKLET = `class W2Capture extends AudioWorkletProcessor {
  constructor(options) { super(); this.samples = new Float32Array(options.processorOptions.frames); this.n = 0; this.start = null; this.absent = 0; this.sound = 0;
    this.port.onmessage = () => this.port.postMessage({start: this.start, absent: this.absent, sound: this.sound, samples: this.samples.subarray(0, this.n)}); }
  process(inputs) {
    if (this.start === null) this.start = currentFrame;
    const channel = inputs[0] && inputs[0][0], count = Math.min(128, this.samples.length - this.n);
    if (!channel) this.absent += count;
    for (let i = 0; i < count; i++) { const value = channel ? channel[i] : 0; if (value) this.sound++; this.samples[this.n + i] = value; }
    this.n += count;
    return true;
  }
}
registerProcessor('w2-capture', W2Capture);`;

// Play one source from 0 through MediaElementAudioSourceNode → AudioWorkletNode. The source node is created before the
// element loads (Playwright WebKit never advances an element routed after loading). Every 15 ms the main thread pairs
// the element's currentTime with the render clock (context.currentTime): in headless Chromium they track at slope 1.0000
// with ~0.2 ms residual, while getOutputTimestamp drifts by several percent. The capture latency is common to all sources.
async function capture(page, source, served = false) {
  return page.evaluate(async ({source, served, seconds, last, worklet}) => {
    // Every asynchronous stage has its own deadline, so a stalled engine names the stage instead of the test timeout.
    const within = (promise, limit, stage) => Promise.race([promise, new Promise((_, reject) =>
      setTimeout(() => reject(Error(`${stage} timed out after ${limit} ms (${source})`)), limit))]);
    // Chromium can play a same-origin reference Blob directly. WebKit uses
    // real HTTP byte ranges to keep the independent media process supplied.
    const blobUrl = source === 'reference' && !served
      ? URL.createObjectURL(await (await fetch('/__w2/reference.wav')).blob())
      : null;
    const url = source === 'reference' ? (blobUrl ?? '/reference.wav') : source;
    const context = new AudioContext({sampleRate: 48000});
    // Playwright's WebKit can lock up for good when the worklet arrives while the output is just starting: the page
    // and its audio thread wait for each other, and no deadline of the page runs any more. Load it first, start then.
    // Chromium keeps its order: a pause here can shift what it plays by a few of its audio blocks.
    if (/apple/i.test(navigator.vendor)) await within(context.suspend(), 5000, 'context suspend');
    const module = URL.createObjectURL(new Blob([worklet], {type: 'text/javascript'}));
    await within(context.audioWorklet.addModule(module), 10000, 'worklet load');
    URL.revokeObjectURL(module);
    await within(context.resume(), 5000, 'context resume');
    const element = new Audio();
    element.preload = 'auto';
    const input = context.createMediaElementSource(element);
    element.src = url;
    await within(new Promise((resolve, reject) => {
      element.addEventListener('canplaythrough', resolve, {once: true});
      element.addEventListener('error', () => reject(Error(`media error ${element.error?.code} for ${source}`)), {once: true});
      element.load();
    }), 15000, 'canplaythrough');
    const node = new AudioWorkletNode(context, 'w2-capture', {numberOfInputs: 1, numberOfOutputs: 1, outputChannelCount: [1],
      processorOptions: {frames: Math.ceil((seconds + 5) * context.sampleRate)}});
    input.connect(node); node.connect(context.destination);
    const clock = () => context.currentTime;
    const marks = [];
    await within(element.play(), 5000, 'play');
    const timer = setInterval(() => { if (!element.paused) marks.push([clock(), element.currentTime]); }, 15);
    await new Promise(resolve => setTimeout(resolve, seconds * 1000));
    // On a busy machine the sound falls behind the time of day: the last pulse has to be played, too.
    for (const until = performance.now() + 4000; element.currentTime < last + .5 && performance.now() < until;) await new Promise(resolve => setTimeout(resolve, 15));
    clearInterval(timer);
    element.pause();
    const captured = await within(new Promise(resolve => { node.port.onmessage = event => resolve(event.data); node.port.postMessage('flush'); }), 5000, 'capture flush');
    input.disconnect(); node.disconnect();
    // What a silent capture needs for an explanation: did the graph get a source at all, and how far did the element play.
    const state = {frames: captured.samples.length, absent: captured.absent, sound: captured.sound, time: element.currentTime, ready: element.readyState, network: element.networkState, error: element.error?.code ?? null};
    const duration = element.duration, sampleRate = context.sampleRate;
    await within(context.close(), 5000, 'context close');
    if (blobUrl) URL.revokeObjectURL(blobUrl);
    const view = new Uint8Array(captured.samples.buffer, captured.samples.byteOffset, captured.samples.byteLength);
    let text = '';
    for (let i = 0; i < view.length; i += 0x8000) text += String.fromCharCode(...view.subarray(i, i + 0x8000));
    return {pcm: btoa(text), start: captured.start, marks, duration, sampleRate, state};
  }, {source, served, seconds: PLAY_SECONDS, last: PULSES.at(-1), worklet: CAPTURE_WORKLET});
}

const median = values => { const sorted = [...values].sort((a, b) => a - b); return sorted[Math.floor(sorted.length / 2)]; };
const decodePcm = base64 => { const bytes = Buffer.from(base64, 'base64'), pcm = new Float32Array(bytes.length / 4);
  for (let i = 0; i < pcm.length; i++) pcm[i] = bytes.readFloatLE(i * 4); return pcm; };

// Find pulse k near sample index `center` (±radius s, default 100 ms) by normalized cross-correlation with its own
// template; returns the sub-sample peak index and the correlation coefficient.
function locate(pcm, rate, k, center, label, radiusSeconds = 0.1) {
  const half = Math.round(0.03 * rate), template = Float64Array.from({length: 2 * half + 1}, (_, j) => burst(k, PULSES[k] + (j - half) / rate));
  const energy = template.reduce((sum, value) => sum + value * value, 0), radius = Math.round(radiusSeconds * rate);
  let best = {score: -Infinity}; const raw = new Map();
  for (let lag = Math.max(half, center - radius); lag <= Math.min(pcm.length - half - 1, center + radius); lag++) {
    let dot = 0, power = 0;
    for (let j = 0; j <= 2 * half; j++) { const value = pcm[lag - half + j]; dot += template[j] * value; power += value * value; }
    raw.set(lag, dot);
    const score = power > 0 ? dot / Math.sqrt(energy * power) : 0;
    if (score > best.score) best = {score, lag};
  }
  assert.ok(Number.isFinite(best.lag), `${label}: pulse ${k} search window outside the audio`);
  const [a, b, c] = [raw.get(best.lag - 1) ?? 0, raw.get(best.lag), raw.get(best.lag + 1) ?? 0];
  return {index: best.lag + (a - 2 * b + c !== 0 ? 0.5 * (a - c) / (a - 2 * b + c) : 0), correlation: best.score};
}
const summary = (label, pulses, extra) => { const offsets = pulses.map(pulse => pulse.offset);
  return {label, offset: median(offsets), spread: Math.max(...offsets) - Math.min(...offsets), correlation: Math.min(...pulses.map(p => p.correlation)), pulses: pulses.length, each: pulses, ...extra}; };

// Compare two measurements pulse by pulse: every marker must agree within the limit (no median, no spread allowance).
function perPulse(a, b, limit, what) {
  assert.deepEqual(a.each.map(p => p.k), b.each.map(p => p.k), `${what}: the same markers are measured`);
  const deltas = a.each.map((p, i) => p.offset - b.each[i].offset);
  assert.ok(deltas.every(delta => Math.abs(delta) <= limit), `${what}: per-marker differences ${JSON.stringify(deltas.map(ms))} ms exceed ${ms(limit)} ms`);
  return deltas;
}

// Media-element playback without currentTime: locate every marker in order and report each interval between consecutive
// markers against its content interval, plus the cumulative drift. Used where currentTime cannot be tied to the rendered
// audio; it does not measure element-time alignment.
function continuity(result, label) {
  const pcm = decodePcm(result.pcm), rate = result.sampleRate;
  const marks = PULSES.flatMap((time, k) => time > PLAY_SECONDS - 0.5 ? [] : [k]);
  const found = [locate(pcm, rate, 0, Math.round(1.5 * rate), label, 1.5)];
  for (const k of marks.slice(1)) found.push(locate(pcm, rate, k, Math.round(found.at(-1).index + (PULSES[k] - PULSES[k - 1]) * rate), label));
  const pulses = marks.map((k, i) => ({k, correlation: found[i].correlation,
    offset: i === 0 ? 0 : (found[i].index - found[i - 1].index) / rate - (PULSES[k] - PULSES[k - 1]),
    drift: (found[i].index - found[0].index) / rate - (PULSES[k] - PULSES[0]), position: found[i].index / rate}));
  return summary(label, pulses, {duration: result.duration, sampleRate: rate,
    peak: pcm.reduce((max, value) => Math.max(max, Math.abs(value)), 0)});
}

// Playback: map captured frames to element time (fit over the steady part), then locate each pulse.
// offset = element time at which the pulse is heard − its content time.
function analyze(result, label) {
  const pcm = decodePcm(result.pcm), rate = result.sampleRate;
  const marks = result.marks.filter(([, time]) => time > 0.3 && time < PLAY_SECONDS - 0.3);
  assert.ok(marks.length > 50, `${label}: too few clock pairs while playing (${marks.length})`);
  const xs = marks.map(([clock]) => clock), ys = marks.map(([, time]) => time);
  const mx = xs.reduce((a, b) => a + b) / xs.length, my = ys.reduce((a, b) => a + b) / ys.length;
  // Least-squares element time = slope × render time + base; the slope is fitted, and asserted close to 1 separately.
  const slope = xs.reduce((sum, x, i) => sum + (x - mx) * (ys[i] - my), 0) / xs.reduce((sum, x) => sum + (x - mx) ** 2, 0);
  const base = my - slope * mx, at = index => slope * (result.start + index) / rate + base;
  const jitter = median(marks.map(([clock, time]) => Math.abs(time - (slope * clock + base))));
  const peak = pcm.reduce((max, value) => Math.max(max, Math.abs(value)), 0);
  const pulses = PULSES.flatMap((time, k) => time > PLAY_SECONDS - 0.5 ? [] : [k]).map(k => {
    const found = locate(pcm, rate, k, Math.round((PULSES[k] - base) / slope * rate) - result.start, label);
    return {k, correlation: found.correlation, offset: at(found.index) - PULSES[k]};
  });
  return summary(label, pulses, {slope, jitter, peak, duration: result.duration, sampleRate: rate});
}

// The engine's own decoder (decodeAudioData) with no clocks: offset = decoded sample position − content time. A decoder
// that ignores the edit list shows the 1024-sample priming as +21.3 ms.
async function decodeContent(page, source, label) {
  const result = await page.evaluate(async ({source}) => {
    const within = (promise, limit, stage) => Promise.race([promise, new Promise((_, reject) =>
      setTimeout(() => reject(Error(`${stage} timed out after ${limit} ms (${source})`)), limit))]);
    const bytes = await within(fetch(source === 'reference' ? '/__w2/reference.wav' : source, {cache: 'no-store'}).then(r => r.arrayBuffer()), 15000, 'fetch');
    const buffer = await within(new OfflineAudioContext(2, 48000, 48000).decodeAudioData(bytes), 15000, 'decodeAudioData');
    const data = buffer.getChannelData(0).slice(0, Math.min(buffer.length, 10 * buffer.sampleRate));
    const view = new Uint8Array(data.buffer);
    let text = '';
    for (let i = 0; i < view.length; i += 0x8000) text += String.fromCharCode(...view.subarray(i, i + 0x8000));
    return {pcm: btoa(text), sampleRate: buffer.sampleRate, duration: buffer.duration};
  }, {source});
  const pcm = decodePcm(result.pcm), rate = result.sampleRate;
  const pulses = PULSES.map((time, k) => { const found = locate(pcm, rate, k, Math.round(time * rate), label);
    return {k, correlation: found.correlation, offset: found.index / rate - time}; });
  return summary(label, pulses, {duration: result.duration, sampleRate: rate});
}

const ms = value => Math.round(value * 10000) / 10;
function assertMeasured(m) {
  assert.ok(m.peak > 0.05, `${m.label}: captured audio is silent (peak ${m.peak})`);
  assert.ok(Math.abs(m.slope - 1) < 0.02, `${m.label}: currentTime advances at ${m.slope} × the captured audio`);
  assert.ok(m.correlation >= MIN_CORRELATION, `${m.label}: a pulse marker does not match its content (correlation ${m.correlation.toFixed(3)})`);
  assert.ok(m.spread < 0.01, `${m.label}: pulse offsets spread ${ms(m.spread)} ms`);
}

// A local DLNA MediaRenderer that completes every SOAP action and keeps reporting PLAYING until the test disconnects.
// While the Host's cast session is active and owns playback (media_output.target "cast"), the ear worker yields to
// casting (plan §1.10.5, transcode.rs cast_busy): queued conversions do not start. This is a held barrier, not a timer.
// Network: the production description validator accepts only a private IPv4 address (purek/room.rs local_address;
// loopback is a unit-test-only allowance). Same requirement and detection as ktv_assistance_support.receiver, which the
// Linux CI browser jobs already run.
const RENDERER_DESCRIPTION = '<root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>' +
  '<UDN>uuid:w2-playing-renderer</UDN><friendlyName>W2 renderer</friendlyName><serviceList>' + ['ConnectionManager', 'AVTransport'].map(s =>
  `<service><serviceType>urn:schemas-upnp-org:service:${s}:1</serviceType><controlURL>/${s}</controlURL></service>`).join('') + '</serviceList></device></root>';
const soapResponse = (action, service, fields = '') => '<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body>' +
  `<u:${action}Response xmlns:u="urn:schemas-upnp-org:service:${service}:1">${fields}</u:${action}Response></s:Body></s:Envelope>`;
async function playingRenderer(t) {
  const ip = Object.values(networkInterfaces()).flat().find(x => x?.family === 'IPv4' && !x.internal
    && (/^(10\.|192\.168\.)/.test(x.address) || /^172\.(1[6-9]|2\d|3[01])\./.test(x.address)))?.address;
  assert.ok(ip, 'a real private local interface is required for the production URL validator; loopback is not a product exception');
  const state = {actions: [], transport: 'STOPPED', started: 0, uri: null, pulls: [], requests: []};
  const time = seconds => [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, Math.floor(seconds) % 60].map(v => String(v).padStart(2, '0')).join(':');
  const server = http.createServer(async (request, response) => {
    const parts = []; for await (const part of request) parts.push(part);
    const body = Buffer.concat(parts).toString('utf8');
    response.setHeader('Content-Type', 'text/xml');
    if (request.method === 'GET') return response.end(RENDERER_DESCRIPTION);
    const action = String(request.headers.soapaction || '').match(/#([^"\s]+)/)?.[1] ?? '';
    const service = request.url === '/ConnectionManager' ? 'ConnectionManager' : 'AVTransport';
    state.actions.push(action);
    if (action === 'GetProtocolInfo') return response.end(soapResponse(action, service,
      '<Source/><Sink>http-get:*:video/mp4:*,http-get:*:video/MP2T:*,http-get:*:audio/mp4:*</Sink>'));
    if (action === 'SetAVTransportURI') {
      state.uri = body.match(/<CurrentURI>([\s\S]*?)<\/CurrentURI>/)?.[1]?.replaceAll('&amp;', '&') ?? null;
      return response.end(soapResponse(action, service));
    }
    if (action === 'Play') {
      state.transport = 'PLAYING'; state.started = Date.now(); response.end(soapResponse(action, service));
      // Behave like a renderer: open the media and read a bounded prefix.
      if (state.uri) state.pulls.push(new Promise(resolve => {
        const get = http.get(state.uri, media => {
          let size = 0;
          media.on('data', chunk => { size += chunk.length; if (size > 256 * 1024) media.destroy(); });
          media.on('close', () => resolve(media.statusCode)); media.on('error', () => resolve(media.statusCode));
        });
        state.requests.push(get);
        get.on('error', error => resolve(error.code)); get.on('close', () => resolve('closed')); get.setTimeout(10000, () => get.destroy());
      }));
      return;
    }
    if (action === 'Stop') { state.transport = 'STOPPED'; return response.end(soapResponse(action, service)); }
    if (action === 'Pause') { state.transport = 'PAUSED_PLAYBACK'; return response.end(soapResponse(action, service)); }
    if (action === 'GetTransportInfo') return response.end(soapResponse(action, service, `<CurrentTransportState>${state.transport}</CurrentTransportState>`));
    if (action === 'GetPositionInfo') {
      const position = state.transport === 'PLAYING' ? (Date.now() - state.started) / 1000 : 0;
      return response.end(soapResponse(action, service, `<TrackDuration>${time(90)}</TrackDuration><RelTime>${time(position)}</RelTime>`));
    }
    return response.end(soapResponse(action, service));
  });
  await new Promise(resolve => server.listen(0, '0.0.0.0', resolve));
  t.after(async () => {
    // Outbound media pulls are owned by the renderer: destroy them and wait until each has settled.
    for (const request of state.requests) request.destroy();
    await Promise.all(state.pulls);
    server.closeAllConnections(); await new Promise(resolve => server.close(resolve));
  });
  return {state, description: `http://${ip}:${server.address().port}/description.xml`};
}
// The barrier: the cast session is active and owns playback.
const castState = async host => { const s = await host.api('/api/state');
  return {phase: s.cast?.phase, target: s.media_output?.target, status: s.media_output?.status, error: s.media_output?.last_error ?? null,
    failure: s.media_output?.failure ?? null, castError: s.cast?.error ?? s.cast?.last_error ?? null}; };
const castHolds = async host => { const s = await castState(host); return s.phase === 'active' && s.target === 'cast'; };

for (const engine of [chromium, webkit]) {
  const engineName = engine.name();
  // Media-element alignment against currentTime is measured in Chromium. Playwright WebKit on Linux renders the audio but
  // its currentTime does not follow the rendered clock, so its element-time alignment is reported as unverified.
  const title = engineName === 'chromium'
    ? 'chromium ear monitor transcodes FLAC 24/96 to AAC-LC, trims priming and plays every marker within 5 ms of an ordinary AAC song [W2]'
    : 'webkit ear monitor transcodes FLAC 24/96 to AAC-LC, trims priming (decoder) and plays every marker in order; element-time alignment unverified [W2]';
  test(title, {skip: !linux, timeout: 360000}, async t => {
      const companion = requireCompanion();
      const flacHost = await startHost(flacTrack, companion), aacHost = await startHost(aacTrack, companion);
      const browser = await engine.launch({headless: true, ...(engineName === 'chromium' ? {args: ['--autoplay-policy=no-user-gesture-required']} : {})});
      t.after(() => browser.close());
      const flacDigest = sha256(readFileSync(flacTrack));

      // 1. Contract inside a held preparing window: a cast session that is active and owns playback makes the ear worker
      // yield, so the FLAC track is preparing, its audio 409s with retry_after_ms, the original is served, and this still
      // holds 1.5 s later with the barrier still in place. Only the explicit disconnect ends the window.
      const {page: remote, errors} = await openRemote(t, browser, flacHost, engineName);
      const renderer = await playingRenderer(t);
      await flacHost.api('/api/purek/prepare', {url: renderer.description});
      await flacHost.api('/api/cast/connect', {});
      await waitFor(() => castHolds(flacHost), 'cast session active and owning playback', 30000)
        .catch(async error => assert.fail(`${error.message}: ${JSON.stringify({cast: await castState(flacHost), actions: renderer.state.actions})}`));
      const assertPreparing = async label => {
        const {track} = await trackState(remote, 'p2_instrumental');
        assert.deepEqual({state: track.state, delivery: track.delivery, retry: track.retry_after_ms, codec: track.source_codec, rate: track.source_rate},
          {state: 'preparing', delivery: 'original', retry: 2000, codec: 'flac', rate: 96000}, `${label}: ${JSON.stringify(track)}`);
        assert.match(track.url, /\?v=1$/);
        assert.ok(track.original_url, 'a transcoded track always lists original_url');
        const audio = await fetchMedia(remote, track.url);
        assert.equal(audio.status, 409, `${label}: audio while preparing: ${JSON.stringify(audio.body)}`);
        assert.equal(audio.body?.code, 'ear_track_preparing');
        assert.equal(audio.body?.retry_after_ms ?? audio.body?.extra?.retry_after_ms, 2000, `${label}: 409 carries retry_after_ms: ${JSON.stringify(audio.body)}`);
        assert.ok(await castHolds(flacHost), `${label}: the cast barrier still holds: ${JSON.stringify(await castState(flacHost))}`);
        return track;
      };
      const first = await assertPreparing('first tracks response');
      const original = await fetchMedia(remote, first.original_url);
      assert.equal(original.status, 200, 'original is served while preparing');
      assert.equal(original.digest, flacDigest, 'original_url returns the cached FLAC bytes');
      await new Promise(resolve => setTimeout(resolve, 1500));
      await assertPreparing('1.5 s later');
      // Release: only the explicit disconnect ends the barrier.
      await flacHost.api('/api/cast/disconnect', {});
      await waitFor(async () => { const s = await castState(flacHost); return s.phase === 'idle' && s.target === 'local'; }, 'cast idle after disconnect', 15000);
      // 2. The product engine. While a cast owns the output the Remote engine is output_unavailable by design
      // (docs/ear-monitor.md), so it is enabled after the release. Its first tracks answer may legitimately be preparing
      // or already ready (the conversion is queued, then the snapshot is taken separately), so only the end state is
      // asserted here. The deterministic 409 + retry_after_ms contract is the held p2 window above; the engine's
      // preparing behaviour (status, ≥2 s re-poll, then transcoded audio) is covered with stubbed catalogs by
      // tests/ear_monitor.test.mjs ("preparing polls no faster than two seconds then starts transcoded audio…"), and its
      // status line by tests/remote_ear_monitor_ui_browser.test.mjs ("status line … follow the engine model").
      await setEngine(remote, true);
      await waitEngineTrack(remote, flacHost, {state: 'ready', delivery: 'transcoded'}, 30000);
      console.log(`W2 ${engineName} held window: renderer actions ${JSON.stringify([...new Set(renderer.state.actions)])}, engine trace ${JSON.stringify(await remote.evaluate(() => window.__earTrace))}`);
      assert.ok(await remote.locator('#ear-monitor-fallback').isHidden(), 'no not-transcoded notice for a transcoded track');
      await setEngine(remote, false);

      // 3. Derived file: AAC-LC 48 kHz, immutable versioned URL, 1024-sample priming declared by the edit list.
      const ready = await waitTrack(remote, 'p2_instrumental', track => track.state === 'ready', 'p2 transcoded');
      assert.deepEqual({delivery: ready.track.delivery, mime: ready.track.mime, codec: ready.track.codec},
        {delivery: 'transcoded', mime: 'audio/mp4', codec: 'mp4a.40.2'});
      assert.match(ready.track.url, /\?v=1$/);
      const head = await fetchMedia(remote, ready.track.url, {range: 'bytes=0-65535', bytes: true});
      assert.equal(head.status, 206);
      assert.equal(head.cacheControl, 'private, max-age=31536000, immutable');
      const timing = mp4Timing(head.buffer);
      assert.deepEqual({movie: timing.movieTimescale, media: timing.mediaTimescale, edits: timing.edits},
        {movie: 48000, media: 48000, edits: [{duration: SOURCE_SECONDS * 48000, mediaTime: 1024}]},
        `derived MP4 edit list: ${JSON.stringify(timing)}`);

      // 4. The ordinary AAC song: listed as the original, no original_url, same decode path in the browser.
      const {page: aacRemote, errors: aacErrors} = await openRemote(t, browser, aacHost, engineName);
      const plain = await trackState(aacRemote, 'p1_original');
      assert.deepEqual({state: plain.track.state, delivery: plain.track.delivery, original: plain.track.original_url ?? null},
        {state: 'ready', delivery: 'original', original: null}, JSON.stringify(plain.track));
      await setEngine(aacRemote, true);
      await waitEngineTrack(aacRemote, aacHost, {state: 'ready', delivery: 'original'}, 15000);
      await setEngine(aacRemote, false);
      const control = mp4Timing((await fetchMedia(aacRemote, plain.track.url, {range: 'bytes=0-65535', bytes: true})).buffer);

      // 5a. Each engine's own decoder (decodeAudioData), with no clocks: the PCM reference, the transcoded track and the
      // ordinary AAC song must place every marker at its content time. Untrimmed priming would show as +21.3 ms.
      const {page: flacMeter, errors: flacMeterErrors} = await openMeter(t, browser, remote, flacHost);
      const {page: aacMeter, errors: aacMeterErrors} = await openMeter(t, browser, aacRemote, aacHost);
      const decoded = [await decodeContent(flacMeter, 'reference', `${engineName} decoded reference`),
        await decodeContent(flacMeter, ready.track.url, `${engineName} decoded transcoded`),
        await decodeContent(aacMeter, plain.track.url, `${engineName} decoded ordinary AAC`)];
      const [decodedRef, decodedTranscoded, decodedAac] = decoded;
      console.log(`W2 ${engineName} decoded: ` + JSON.stringify(decoded.map(m => ({label: m.label, offset: ms(m.offset), spread: ms(m.spread),
        correlation: +m.correlation.toFixed(3), duration: m.duration}))) + ` control edit list ${JSON.stringify(control.edits)}`);
      for (const m of decoded) {
        assert.ok(m.correlation >= MIN_CORRELATION, `${m.label}: a pulse marker does not match its content (correlation ${m.correlation.toFixed(3)})`);
        assert.ok(m.each.every(p => Math.abs(p.offset) <= DECODED_TOLERANCE_S),
          `${m.label}: every marker decodes at its content time (${JSON.stringify(m.each.map(p => ms(p.offset)))} ms)`);
      }
      perPulse(decodedTranscoded, decodedRef, DECODED_TOLERANCE_S, `${engineName} decoded transcoded − reference (priming trimmed)`);
      perPulse(decodedTranscoded, decodedAac, CLASS_DIFFERENCE_S, `${engineName} decoded transcoded − ordinary AAC`);
      // The MP4 edit list above checks the exact encoded duration. Some WebKit
      // decoders return one partial frame less for both AAC tracks. A companion
      // duration defect must still differ from the ordinary AAC control.
      assert.ok(Math.abs(decodedTranscoded.duration - decodedAac.duration) <= 0.005,
        `decoded durations differ: transcoded ${decodedTranscoded.duration} s, AAC ${decodedAac.duration} s`);
      const decoderTail = engineName === 'webkit' ? 1024 / decodedAac.sampleRate : 0.005;
      assert.ok(Math.abs(decodedAac.duration - SOURCE_SECONDS) <= decoderTail,
        `AAC control decoded duration ${decodedAac.duration} s`);

      // 5b. Media-element playback (the Remote engine's path) through MediaElementAudioSourceNode.
      const served = engineName === 'webkit', reference = served ? await openReference(t, browser) : null;
      const played = [await capture(reference ?? flacMeter, 'reference', served), await capture(flacMeter, ready.track.url),
        await capture(reference ?? aacMeter, 'reference', served), await capture(aacMeter, plain.track.url)];
      const playedLabels = ['reference (FLAC Host)', 'transcoded', 'reference (AAC Host)', 'ordinary AAC'].map(label => `${engineName} played ${label}`);
      if (engineName === 'chromium') {
        // Every marker, relative to the same page's PCM reference: transcoded within 5 ms of the reference (untrimmed
        // priming would be +21.3 ms) and within 5 ms of the ordinary AAC song.
        const [transcodedRef, transcoded, aacRef, aac] = played.map((result, i) => analyze(result, playedLabels[i]));
        for (const measured of [transcodedRef, transcoded, aacRef, aac]) assertMeasured(measured);
        const primed = perPulse(transcoded, transcodedRef, PRIMING_TOLERANCE_S, 'played transcoded − reference (priming trimmed)');
        const control = aac.each.map((p, i) => p.offset - aacRef.each[i].offset);
        const classes = primed.map((delta, i) => delta - control[i]);
        assert.ok(classes.every(delta => Math.abs(delta) <= CLASS_DIFFERENCE_S),
          `played transcoded vs ordinary AAC per-marker differences ${JSON.stringify(classes.map(ms))} ms exceed ${ms(CLASS_DIFFERENCE_S)} ms`);
        console.log(`W2 ${engineName} played per marker: transcoded−reference ${JSON.stringify(primed.map(ms))} ms, AAC−reference ` +
          `${JSON.stringify(control.map(ms))} ms, difference ${JSON.stringify(classes.map(ms))} ms; ` + JSON.stringify([transcodedRef, transcoded, aacRef, aac]
            .map(m => ({label: m.label, correlation: +m.correlation.toFixed(3), slope: +m.slope.toFixed(4), jitter: ms(m.jitter), duration: m.duration}))));
        assert.ok(Math.abs(transcoded.duration - SOURCE_SECONDS) <= 0.005, `transcoded duration ${transcoded.duration} s excludes priming and padding`);
      } else {
        // Playwright WebKit (headless Linux, GStreamer) renders the audio, but its element currentTime does not follow
        // the rendered clock (rate 0.95–0.99 against context.currentTime), so element-time alignment is UNVERIFIED here
        // and left to physical-device evidence. What is asserted: every marker of every source is played, matches its
        // content and appears in order, and the transcoded duration excludes priming. Interval errors are recorded, not
        // asserted: headless WebKit on Linux/WSL drops whole 128-frame render quanta (2.67 ms steps) on the PCM reference
        // as well, so they reflect WebKit audio rendering, not the transcode.
        const stats = played.map((result, i) => {
          const measured = continuity(result, playedLabels[i]), pairs = result.marks.filter(([, time]) => time > 0.3);
          const firstPair = pairs[0], lastPair = pairs.at(-1);
          return {...measured, rate: firstPair && lastPair && lastPair[0] > firstPair[0] ? (lastPair[1] - firstPair[1]) / (lastPair[0] - firstPair[0]) : null};
        });
        console.log(`W2 ${engineName} played continuity per marker (element-time alignment unverified): ` + JSON.stringify(stats.map(s => ({label: s.label,
          interval: s.each.map(p => ms(p.offset)), drift: s.each.map(p => ms(p.drift)), correlation: +s.correlation.toFixed(3), peak: +s.peak.toFixed(3), duration: s.duration, rate: s.rate && +s.rate.toFixed(4)}))));
        for (const s of stats) {
          assert.equal(s.pulses, PULSES.filter(time => time <= PLAY_SECONDS - 0.5).length, `${s.label}: every marker is measured`);
          assert.ok(s.correlation >= MIN_CORRELATION, `${s.label}: a played marker does not match its content (correlation ${s.correlation.toFixed(3)}): ${JSON.stringify(played[stats.indexOf(s)].state)}`);
          assert.ok(s.each.every((p, i) => i === 0 || p.position > s.each[i - 1].position),
            `${s.label}: markers play in content order (${JSON.stringify(s.each.map(p => +p.position.toFixed(4)))} s)`);
        }
        assert.ok(Math.abs(stats[1].duration - SOURCE_SECONDS) <= 0.005, `transcoded duration ${stats[1].duration} s excludes priming and padding`);
        t.diagnostic('UNVERIFIED: WebKit media-element alignment against currentTime (≤5 ms) is not measurable in Playwright WebKit on Linux');
        t.diagnostic(`WebKit marker intervals (recorded; 128-frame render drops also occur on the PCM reference): ${JSON.stringify(stats.map(s => s.each.map(p => ms(p.offset))))} ms`);
      }
      assert.deepEqual(errors, []);
      assert.deepEqual(aacErrors, []);
      assert.deepEqual([...flacMeterErrors, ...aacMeterErrors], []);
    });

  test(`${engineName} ear monitor without a companion serves the FLAC original as original_fallback [W2]`,
    {skip: !linux, timeout: 180000}, async t => {
      const host = await startHost(flacTrack, null);
      const browser = await engine.launch({headless: true});
      t.after(() => browser.close());
      const {page: remote, errors} = await openRemote(t, browser, host, engineName);
      const failed = await waitTrack(remote, 'p1_original', track => track.state !== 'preparing', 'fallback decided', 15000);
      assert.deepEqual({state: failed.track.state, delivery: failed.track.delivery, reason: failed.track.reason},
        {state: 'failed', delivery: 'original_fallback', reason: 'ear_transcode_unavailable'}, JSON.stringify(failed.track));
      assert.match(failed.track.url, /\?v=1$/);
      assert.ok(failed.track.original_url, 'a fallback track still lists original_url');
      const served = await fetchMedia(remote, failed.track.url);
      assert.equal(served.status, 200);
      assert.equal(served.cacheControl, 'private, no-store', 'a fallback audio response is never cached as the derived track');
      assert.equal(served.digest, sha256(readFileSync(flacTrack)), 'the fallback serves the original FLAC bytes');
      await setEngine(remote, true);
      await waitEngineTrack(remote, host, {delivery: 'original_fallback'}, 15000);
      const notice = remote.locator('#ear-monitor-fallback');
      await notice.waitFor({state: 'visible', timeout: 5000});
      assert.equal((await notice.textContent()).trim(), '未转码，延迟可能不同');
      await setEngine(remote, false);
      assert.deepEqual(errors, []);
    });
}
