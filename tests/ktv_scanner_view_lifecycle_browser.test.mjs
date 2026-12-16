// The live camera belongs to the scan view while the user can see and use it.
// The production scanner surface stops its camera tracks as soon as the view
// leaves the screen (scrolled away inside a panel, an ancestor hidden, inert or
// invisible, a modal layer above it, the page in the background) and asks for
// the camera again when the same view becomes usable. Explicit stops (closing a
// panel, a new session) never come back; a background pause through suspend()
// does. Chromium's fake capture device supplies real MediaStreamTracks; the page
// records every request, every track and the most tracks live at once.
import assert from 'node:assert/strict';
import test from 'node:test';
import {createServer} from 'node:http';
import {readFileSync, writeFileSync, mkdtempSync, rmSync} from 'node:fs';
import {createRequire} from 'node:module';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {chromium} from 'playwright';

const asset = name => readFileSync(new URL(`../static/${name}`, import.meta.url));
const page = `<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/styles.css"><link rel="stylesheet" href="/ui-surfaces.css"><link rel="stylesheet" href="/purek-room.css"></head>
<body style="margin:0">
<div id="panel" style="height:420px;overflow:auto"><div id="list" style="height:0"></div><div id="holder"><div id="scan-view"></div></div><div style="height:1600px"></div></div>
<dialog id="over"><p>A confirmation above the scanner</p><button type="button">OK</button></dialog>
<script>
  // Every camera request and its tracks; an optional gate holds a request open.
  window.requests = []; window.gate = null; window.maxLive = 0;
  const native = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  window.live = () => window.requests.flat().filter(track => track.readyState === 'live').length;
  navigator.mediaDevices.getUserMedia = async constraints => {
    const stream = await native(constraints);
    window.requests.push(stream.getTracks());
    window.maxLive = Math.max(window.maxLive, window.live());
    if (window.gate) await window.gate;
    return stream;
  };
  // A controllable document.hidden for background exits.
  window.backgrounded = false;
  Object.defineProperty(document, 'hidden', {configurable: true, get: () => window.backgrounded});
  window.setBackground = value => { window.backgrounded = value; document.dispatchEvent(new Event('visibilitychange')); };
  // An optional gate holds the preview's play() open.
  window.playGate = null;
  const play = HTMLMediaElement.prototype.play;
  HTMLMediaElement.prototype.play = function () { const started = play.call(this); return window.playGate ? window.playGate.then(() => started) : started; };
  // A native detector whose answer can be held, so a decode can finish after the view is covered.
  window.detectGate = null; window.detectCalls = 0; window.decoded = [];
  window.BarcodeDetector = class { async detect(source) { window.detectCalls++; if (window.detectGate) await window.detectGate; return window.detectAnswer ? [{rawValue: window.detectAnswer}] : []; } };
</script>
<script src="/qrcode-generator.js"></script><script src="/qr-decoder.js"></script><script src="/ktv-scanner.js"></script>
<script>
  window.surface = BilikaraKtvScanner.surface({root: document.getElementById("scan-view"), prefix: "test", translate: key => key,
    onDecode(raw) { window.decoded.push(raw); }, onError: error => { window.lastError = error.code; }, onCamera: () => void window.surface.open(), onFile() {}});
</script></body></html>`;

// A Y4M clip whose luma plane draws `text` as a QR code, for Chromium's fake camera.
function qrCameraClip(text, width = 640, height = 480) {
  const qr = createRequire(import.meta.url)('../static/qrcode-generator.js')(0, 'M');
  qr.addData(text); qr.make();
  const count = qr.getModuleCount(), cell = Math.floor(Math.min(width, height) * 0.85 / (count + 8));
  const size = (count + 8) * cell, left = Math.floor((width - size) / 2), top = Math.floor((height - size) / 2);
  const luma = Buffer.alloc(width * height, 235);
  for (let row = 0; row < count; row++) for (let column = 0; column < count; column++) {
    if (!qr.isDark(row, column)) continue;
    for (let y = 0; y < cell; y++) luma.fill(16, (top + (row + 4) * cell + y) * width + left + (column + 4) * cell, (top + (row + 4) * cell + y) * width + left + (column + 5) * cell);
  }
  const frame = Buffer.concat([Buffer.from('FRAME\n'), luma, Buffer.alloc(width * height / 2, 128)]);
  return Buffer.concat([Buffer.from(`YUV4MPEG2 W${width} H${height} F5:1 Ip A1:1 C420jpeg\n`), ...Array(5).fill(frame)]);
}

async function harness(t, {qr = '', open = true} = {}) {
  const http = createServer((request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (path === '/') { response.writeHead(200, {'content-type': 'text/html; charset=utf-8'}).end(page); return; }
    if (!/^\/[a-z0-9-]+\.(css|js)$/.test(path)) { response.writeHead(404).end(); return; }
    let body;
    try { body = asset(path.slice(1)); } catch { response.writeHead(404).end(); return; }
    response.writeHead(200, {'content-type': path.endsWith('.css') ? 'text/css' : 'text/javascript', 'cache-control': 'no-store'}).end(body);
  });
  await new Promise(resolve => http.listen(0, '127.0.0.1', resolve));
  const args = ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'];
  if (qr) {
    const directory = mkdtempSync(path.join(tmpdir(), 'bilikara-scan-view-'));
    t.after(() => rmSync(directory, {recursive: true, force: true}));
    const clip = path.join(directory, 'qr.y4m');
    writeFileSync(clip, qrCameraClip(qr));
    args.push('--use-file-for-fake-video-capture=' + clip);
  }
  const browser = await chromium.launch({args});
  let tab = null, maxLive = 0;
  t.after(async () => {
    try { if (tab) maxLive = await tab.evaluate(() => window.maxLive); } finally { await browser.close(); http.closeAllConnections(); await new Promise(resolve => http.close(resolve)); }
    assert.ok(maxLive <= 1, `never two live cameras at once (${maxLive})`);
  });
  const context = await browser.newContext({viewport: {width: 390, height: 600}, hasTouch: true, isMobile: true});
  await context.grantPermissions(['camera']);
  tab = await context.newPage();
  const errors = [];
  tab.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await tab.goto(`http://127.0.0.1:${http.address().port}/`);
  if (!open) return tab;
  await tab.evaluate(() => window.surface.open());
  await tab.waitForFunction(() => window.live() === 1);
  return tab;
}

const settle = tab => tab.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, 150)))));
const counts = tab => tab.evaluate(() => ({requests: window.requests.length, live: window.live(), preview: !document.getElementById('test-camera-preview').hidden}));
const stopped = tab => tab.waitForFunction(() => window.live() === 0, null, {timeout: 3000});
// Back: exactly `requests` requests, one live track, and the preview shows that very track.
const back = async (tab, requests) => {
  await tab.waitForFunction(requests => window.live() === 1 && window.requests.length === requests, requests, {timeout: 3000});
  await tab.waitForFunction(() => { const video = document.getElementById('test-camera-preview'), latest = window.requests.at(-1);
    return !video.hidden && video.srcObject?.getVideoTracks()[0] === latest.find(track => track.kind === 'video'); }, null, {timeout: 3000});
};
const leave = tab => tab.evaluate(() => { document.getElementById('list').style.height = '900px'; document.getElementById('panel').scrollTop = 0; });
const returnTo = tab => tab.evaluate(() => document.getElementById('holder').scrollIntoView());

test('scrolling the scan view out of its panel stops the camera; scrolling back asks again', async t => {
  const tab = await harness(t);
  // The device list grows above the scanner and pushes it below the panel's edge.
  await leave(tab);
  await stopped(tab);
  assert.deepEqual(await counts(tab), {requests: 1, live: 0, preview: false});
  await returnTo(tab);
  await back(tab, 2);
  assert.deepEqual(await counts(tab), {requests: 2, live: 1, preview: true});
});

test('a view that only touches the panel edge is off screen; one pixel inside asks again', async t => {
  const tab = await harness(t);
  // The view's top sits exactly on the panel's bottom edge: zero visible area.
  await tab.evaluate(() => { const panel = document.getElementById('panel'); panel.scrollTop = 0; document.getElementById('list').style.height = panel.clientHeight + 'px'; });
  await stopped(tab);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 1);
  await tab.evaluate(() => { document.getElementById('panel').scrollTop = 1; });
  await back(tab, 2);
});

test('hiding the scan view stops the camera at once; showing it again asks again', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => { document.getElementById('holder').hidden = true; });
  await stopped(tab);
  await tab.evaluate(() => { document.getElementById('holder').hidden = false; });
  await back(tab, 2);
});

test('an inert scan view stops the camera; usable again it asks again', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => { document.getElementById('panel').inert = true; });
  await stopped(tab);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 1);
  await tab.evaluate(() => { document.getElementById('panel').inert = false; });
  await back(tab, 2);
});

test('an invisible ancestor stops the camera; visible again it asks again', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => { document.getElementById('holder').style.visibility = 'hidden'; });
  await stopped(tab);
  await tab.evaluate(() => { document.getElementById('holder').style.visibility = ''; });
  await back(tab, 2);
});

test('a modal layer above the scan view stops the camera; closing it asks again once', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => document.getElementById('over').showModal());
  await stopped(tab);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 1);
  await tab.evaluate(() => document.getElementById('over').close());
  await back(tab, 2);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 2);
});

test('a background pause (suspend) comes back once while the view is shown', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => window.setBackground(true));
  await stopped(tab);
  // A consumer's own background handler pauses the surface too.
  await tab.evaluate(() => window.surface.suspend());
  await tab.evaluate(() => window.setBackground(false));
  await back(tab, 2);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 2);
  // Back in the background with the view already scrolled away: nothing returns
  // until the view itself is shown again.
  await tab.evaluate(() => window.setBackground(true));
  await stopped(tab);
  await leave(tab);
  await settle(tab);
  await tab.evaluate(() => window.setBackground(false));
  await settle(tab);
  assert.deepEqual(await counts(tab), {requests: 2, live: 0, preview: false});
  await returnTo(tab);
  await back(tab, 3);
});

test('an explicit stop while in the background ends the return', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => window.setBackground(true));
  await stopped(tab);
  // Closing the panel (or a new session) while hidden.
  await tab.evaluate(() => window.surface.stop());
  await tab.evaluate(() => { document.getElementById('holder').hidden = true; });
  await tab.evaluate(() => window.setBackground(false));
  await tab.evaluate(() => { document.getElementById('holder').hidden = false; });
  await settle(tab);
  assert.deepEqual(await counts(tab), {requests: 1, live: 0, preview: false});
});

test('an explicit stop (closing the panel) does not come back when the view reappears', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => window.surface.stop());
  await tab.evaluate(() => { document.getElementById('holder').hidden = true; });
  await settle(tab);
  await tab.evaluate(() => { document.getElementById('holder').hidden = false; });
  await settle(tab);
  assert.deepEqual(await counts(tab), {requests: 1, live: 0, preview: false});
});

test('a busy capture action keeps the return until it is released', async t => {
  const tab = await harness(t);
  await leave(tab);
  await stopped(tab);
  // Another operation locks the capture action while the view comes back.
  await tab.evaluate(() => window.surface.setDisabled(true));
  await returnTo(tab);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 1, 'no request while the action is busy');
  await tab.evaluate(() => window.surface.setDisabled(false));
  await back(tab, 2);
  // Busy, then closed before the release: nothing comes back.
  await leave(tab);
  await stopped(tab);
  await tab.evaluate(() => window.surface.setDisabled(true));
  await returnTo(tab);
  await settle(tab);
  await tab.evaluate(() => { window.surface.stop(); window.surface.setDisabled(false); });
  await settle(tab);
  assert.equal((await counts(tab)).requests, 2);
});

test('a camera that arrives after the view has left is released at once', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => window.surface.stop());
  // Hold the next request open, leave the view, then let the stream arrive.
  await tab.evaluate(() => { let release; window.gate = new Promise(resolve => { release = resolve; }); window.release = release; void window.surface.open(); });
  await tab.waitForFunction(() => window.requests.length === 2);
  await tab.evaluate(() => { document.getElementById('holder').hidden = true; });
  await settle(tab);
  await tab.evaluate(() => { window.gate = null; window.release(); });
  await stopped(tab);
  await settle(tab);
  assert.deepEqual(await counts(tab), {requests: 2, live: 0, preview: false});
  // Shown again: the interrupted scan asks once more.
  await tab.evaluate(() => { document.getElementById('holder').hidden = false; });
  await back(tab, 3);
});

test('a camera that arrives under a modal layer is released at once', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => window.surface.stop());
  await tab.evaluate(() => { let release; window.gate = new Promise(resolve => { release = resolve; }); window.release = release; void window.surface.open(); });
  await tab.waitForFunction(() => window.requests.length === 2);
  await tab.evaluate(() => document.getElementById('over').showModal());
  await tab.evaluate(() => { window.gate = null; window.release(); });
  await stopped(tab);
  await settle(tab);
  assert.equal((await counts(tab)).requests, 2);
  await tab.evaluate(() => document.getElementById('over').close());
  await back(tab, 3);
});

test('a cover while the preview is still starting stops the camera and ends the start', async t => {
  const tab = await harness(t);
  await tab.evaluate(() => window.surface.stop());
  // Hold play(): the camera is attached to the preview but not yet playing.
  await tab.evaluate(() => { let release; window.playGate = new Promise(resolve => { release = resolve; }); window.releasePlay = release;
    window.started = false; window.surface.open().finally(() => { window.started = true; }); });
  await tab.waitForFunction(() => window.requests.length === 2 && document.getElementById('test-camera-preview').srcObject);
  await settle(tab);
  // Same rectangle, same page visibility: only an inert ancestor.
  await tab.evaluate(() => { document.getElementById('panel').inert = true; });
  await stopped(tab);
  assert.equal(await tab.evaluate(() => document.getElementById('test-camera-preview').srcObject), null);
  await tab.waitForFunction(() => window.started, null, {timeout: 3000});
  // The late play() of the old round restarts nothing.
  await tab.evaluate(() => { window.playGate = null; window.releasePlay(); });
  await settle(tab);
  assert.deepEqual(await counts(tab), {requests: 2, live: 0, preview: false});
  await tab.evaluate(() => { document.getElementById('panel').inert = false; });
  await back(tab, 3);
});

test('a code read while the view gets covered is never handed over; uncovered it is', async t => {
  const code = 'https://wx.chunk.cn/projection/login?place_code=covered';
  const tab = await harness(t, {qr: code, open: false});
  // Hold the native answer until the view is covered.
  await tab.evaluate(code => { let release; window.detectGate = new Promise(resolve => { release = resolve; }); window.releaseDetect = release; window.detectAnswer = code; }, code);
  await tab.evaluate(() => void window.surface.open());
  await tab.waitForFunction(() => window.detectCalls > 0, null, {timeout: 5000});
  await tab.evaluate(() => document.getElementById('over').showModal());
  await tab.evaluate(() => { window.detectGate = null; window.releaseDetect(); });
  await stopped(tab);
  await settle(tab);
  assert.deepEqual(await tab.evaluate(() => window.decoded), [], 'nothing handed over while covered');
  // Uncovered: the camera comes back and the same code is read and handed over.
  await tab.evaluate(() => document.getElementById('over').close());
  await tab.waitForFunction(() => window.decoded.length === 1, null, {timeout: 8000});
  assert.deepEqual(await tab.evaluate(() => window.decoded), [code]);
});
