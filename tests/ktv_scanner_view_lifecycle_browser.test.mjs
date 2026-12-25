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
<link rel="stylesheet" href="/styles.css"><link rel="stylesheet" href="/ui-surfaces.css"><link rel="stylesheet" href="/cast-ui.css"></head>
<body style="margin:0">
<div id="panel" style="height:420px;overflow:auto"><div id="list" style="height:0"></div><div id="holder"><div id="scan-view"></div></div><div style="height:1600px"></div></div>
<dialog id="over"><p>A confirmation above the scanner</p><button type="button">OK</button></dialog>
<script>
  // Every camera request and its tracks; an optional gate holds a request open.
  window.requests = []; window.gate = null; window.maxLive = 0;
  const native = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  window.live = () => window.requests.flat().filter(track => track.readyState === 'live').length;
  navigator.mediaDevices.getUserMedia = async constraints => {
    window.constraints = constraints;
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
// `module` pixels for one module; without it the code fills the picture. A distant code stands in a dark room.
function qrCameraClip(text, {width = 640, height = 480, module = 0} = {}) {
  const qr = createRequire(import.meta.url)('../static/qrcode-generator.js')(0, 'M');
  qr.addData(text); qr.make();
  const count = qr.getModuleCount(), cell = module || Math.floor(Math.min(width, height) * 0.85 / (count + 8));
  const size = (count + 8) * cell, left = Math.floor((width - size) / 2), top = Math.floor((height - size) / 2);
  const luma = Buffer.alloc(width * height, module ? 40 : 235);
  if (module) for (let y = top; y < top + size; y++) luma.fill(235, y * width + left, y * width + left + size);
  for (let row = 0; row < count; row++) for (let column = 0; column < count; column++) {
    if (!qr.isDark(row, column)) continue;
    for (let y = 0; y < cell; y++) luma.fill(16, (top + (row + 4) * cell + y) * width + left + (column + 4) * cell, (top + (row + 4) * cell + y) * width + left + (column + 5) * cell);
  }
  const frame = Buffer.concat([Buffer.from('FRAME\n'), luma, Buffer.alloc(width * height / 2, 128)]);
  return Buffer.concat([Buffer.from(`YUV4MPEG2 W${width} H${height} F5:1 Ip A1:1 C420jpeg\n`), ...Array(5).fill(frame)]);
}

async function harness(t, {qr = '', picture = {}, open = true, reader = true, headers = {}} = {}) {
  const http = createServer((request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (path === '/') { response.writeHead(200, {'content-type': 'text/html; charset=utf-8', ...headers}).end(page); return; }
    if (!/^\/[a-z0-9-]+\.(css|js|wasm)$/.test(path) || !reader && path.startsWith('/zxing')) { response.writeHead(404).end(); return; }
    let body;
    try { body = asset(path.slice(1)); } catch { response.writeHead(404).end(); return; }
    response.writeHead(200, {'content-type': path.endsWith('.css') ? 'text/css' : path.endsWith('.wasm') ? 'application/wasm' : 'text/javascript', 'cache-control': 'no-store'}).end(body);
  });
  await new Promise(resolve => http.listen(0, '127.0.0.1', resolve));
  const args = ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'];
  if (qr) {
    const directory = mkdtempSync(path.join(tmpdir(), 'bilikara-scan-view-'));
    t.after(() => rmSync(directory, {recursive: true, force: true}));
    const clip = path.join(directory, 'qr.y4m');
    writeFileSync(clip, qrCameraClip(qr, picture));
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

// A venue's code as long as a real one: 61 modules and more.
const roomCode = `http://wx.chunk.cn/projection/login?bill_id=00000000-0000-4000-8000-000000000000&place_code=101&projection_url=${'QWxs'.repeat(46)}`;
// Two real touches: from `from` to `to` pixels apart, around the middle of the view.
async function pinch(tab, from, to) {
  const box = await tab.locator('#scan-view').boundingBox(), x = box.x + box.width / 2, y = box.y + box.height / 2;
  const session = await tab.context().newCDPSession(tab), at = apart => [{x: x - apart / 2, y, id: 1}, {x: x + apart / 2, y, id: 2}];
  await session.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: at(from)});
  for (let step = 1; step <= 4; step++) await session.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: at(from + (to - from) * step / 4)});
  await session.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
}
const zoomed = tab => tab.evaluate(() => ({label: document.getElementById('test-zoom').textContent, name: document.getElementById('test-zoom').getAttribute('aria-label'),
  picture: Number(/scale\(([\d.]+)\)/.exec(document.getElementById('test-camera-preview').style.transform)?.[1] || 1), page: visualViewport.scale, scrolled: document.getElementById('panel').scrollTop}));

const places = tab => tab.evaluate(() => {
  const view = document.getElementById('scan-view').getBoundingClientRect(), box = name => document.getElementById(name).getBoundingClientRect();
  const zoom = box('test-zoom'), expand = box('test-expand'), gallery = box('test-import');
  return {zoom: [Math.abs(zoom.x + zoom.width / 2 - view.x - view.width / 2) < 1 ? 'middle' : zoom.x, view.bottom - zoom.bottom],
    expand: [view.right - expand.right, 'top', expand.top - view.top], gallery: [view.right - gallery.right, 'bottom', view.bottom - gallery.bottom],
    reached: ['test-zoom', 'test-expand', 'test-import'].every(name => { const b = box(name); return [-21, 21].every(y => document.elementFromPoint(b.x + b.width / 2, b.y + b.height / 2 + y)?.closest('button')?.id === name); })};
});

for (const reader of [true, false]) test(`a code across the room is read without a step closer, and beside the page (${reader ? 'WebAssembly' : 'jsQR'})`, async t => {
  const tab = await harness(t, {reader, qr: roomCode, picture: {width: 1920, height: 1080, module: 1}, open: false});
  await tab.evaluate(() => { window.jsQR = () => { throw new Error('the page itself decodes nothing'); }; void window.surface.open(); });
  await tab.waitForFunction(() => window.decoded.length === 1 || window.lastError, null, {timeout: 15000});
  assert.deepEqual(await tab.evaluate(() => [window.decoded, window.lastError]), [[roomCode], undefined]);
  assert.deepEqual(await tab.evaluate(() => window.constraints), {audio: false, video: {facingMode: {ideal: 'environment'}, width: {ideal: 1920}, height: {ideal: 1080}}});
  assert.deepEqual(await tab.evaluate(() => ['test-zoom', 'test-expand'].map(id => document.getElementById(id).hidden)), [true, true]);
});

for (const reader of [true, false]) test(`two fingers bring the picture closer, for the eye and for the decoder (${reader ? 'WebAssembly' : 'jsQR'})`, async t => {
  const tab = await harness(t, {reader});
  assert.deepEqual(await zoomed(tab), {label: '1×', name: 'ktv.zoom 1×', picture: 1, page: 1, scrolled: 0});
  // Bottom middle for the zoom, corners on the right for the other two; each within reach of a finger.
  assert.deepEqual(await places(tab), {zoom: ['middle', 18], expand: [12, 'top', 12], gallery: [12, 'bottom', 12], reached: true});
  await pinch(tab, 80, 200);
  assert.deepEqual(await zoomed(tab), {label: '2.5×', name: 'ktv.zoom 2.5×', picture: 2.5, page: 1, scrolled: 0});
  // The decoder gets the part that is shown, 2.5 times closer: at the camera's own detail, or for jsQR enlarged twice.
  await tab.evaluate(() => { const detect = window.BarcodeDetector.prototype.detect; window.looks = [];
    window.BarcodeDetector.prototype.detect = function (source) { window.looks.push([source.width, source.height]); return detect.call(this, source); }; });
  const shown = await tab.evaluate(reader => { const video = document.getElementById('test-camera-preview'); return reader ? video.videoHeight / 2.5 : Math.min(800, video.videoHeight / 2.5 * 2); }, reader);
  await tab.waitForFunction(shown => window.looks.at(-1)?.join() === [shown, shown].join(), shown, {timeout: 8000});
  await pinch(tab, 40, 300);
  assert.equal((await zoomed(tab)).label, '5×', 'no further than the picture is worth');
  await pinch(tab, 300, 30);
  assert.deepEqual(await zoomed(tab), {label: '1×', name: 'ktv.zoom 1×', picture: 1, page: 1, scrolled: 0});
  // One hand: the button.
  for (const label of ['2×', '4×', '1×']) { await tab.locator('#test-zoom').click(); assert.equal((await zoomed(tab)).label, label); }
  // The next camera starts at 1× again.
  await tab.locator('#test-zoom').click();
  await tab.evaluate(() => window.surface.stop());
  await tab.evaluate(() => window.surface.open());
  assert.equal((await zoomed(tab)).label, '1×');
  assert.equal((await zoomed(tab)).picture, 1);
});

for (const refuses of [false, true]) test(refuses ? 'a lens that refuses leaves the zoom to the picture' : 'the lens of the camera goes first, the picture only beyond it', async t => {
  const tab = await harness(t, {open: false});
  await tab.evaluate(refuses => {
    window.asked = [];
    Object.assign(MediaStreamTrack.prototype, {getCapabilities: () => ({zoom: {min: .5, max: 3}}), getSettings: () => ({zoom: 1}),
      applyConstraints: async ({advanced: [{zoom}]}) => { window.asked.push(zoom); await new Promise(resolve => setTimeout(resolve, 20)); if (refuses) throw new Error('no'); }});
    void window.surface.open();
  }, refuses);
  await tab.waitForFunction(() => !document.getElementById('test-zoom').hidden);
  await tab.locator('#test-zoom').click();
  await settle(tab);
  assert.deepEqual([await tab.evaluate(() => window.asked), (await zoomed(tab)).picture], [[2], refuses ? 2 : 1]);
  await tab.locator('#test-zoom').click();
  await settle(tab);
  const {label, picture} = await zoomed(tab);
  assert.equal(label, '4×');
  if (refuses) assert.deepEqual([await tab.evaluate(() => window.asked), picture], [[2], 4]);
  else { assert.deepEqual(await tab.evaluate(() => window.asked), [2, 3]); assert.ok(Math.abs(picture - 4 / 3) < .01, String(picture)); }
});

test('the preview fills the screen from inside its dialog and comes back without a new camera', async t => {
  const tab = await harness(t);
  // The panel inside a modal dialog that clips and would hold a fixed child.
  await tab.evaluate(() => { window.surface.stop(); const dialog = document.createElement('dialog'); dialog.id = 'room';
    dialog.style.cssText = 'width:300px;overflow:hidden;backdrop-filter:blur(2px);transform:translateX(0)'; dialog.append(document.getElementById('panel')); document.body.append(dialog); dialog.showModal();
    void window.surface.open(); });
  await back(tab, 2);
  const box = () => tab.evaluate(() => { const r = document.getElementById('scan-view').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; });
  const small = await box(), large = [0, 0, 390, 600], expand = tab.locator('#test-expand');
  await expand.click();
  assert.deepEqual(await box(), large);
  assert.deepEqual(await places(tab), {zoom: ['middle', 18], expand: [12, 'top', 12], gallery: [12, 'bottom', 12], reached: true});
  assert.deepEqual(await expand.evaluate(node => [node.getAttribute('aria-expanded'), node.getAttribute('aria-label'), document.activeElement === node]), ['true', 'ktv.shrink', true]);
  await settle(tab);
  await pinch(tab, 80, 240);
  assert.equal((await zoomed(tab)).label, '3×');
  // Escape and the system's Back (a cancel event) shrink it; the dialog stays.
  for (const leave of ['Escape', 'cancel', 'button']) {
    if (leave === 'Escape') await tab.keyboard.press('Escape');
    else if (leave === 'cancel') assert.equal(await tab.evaluate(() => document.getElementById('room').dispatchEvent(new Event('cancel', {cancelable: true}))), false);
    else await expand.click();
    assert.deepEqual(await box(), small, leave);
    assert.equal(await tab.evaluate(() => document.getElementById('room').open), true, leave);
    await settle(tab);
    if (leave !== 'button') { await expand.click(); assert.deepEqual(await box(), large); }
  }
  assert.deepEqual(await counts(tab), {requests: 2, live: 1, preview: true}, 'one camera all the time');
  assert.equal((await zoomed(tab)).label, '3×', 'the zoom stays');
  // Whatever ends the scan ends the large view: the answer stands in the panel.
  await expand.click();
  await tab.evaluate(() => { window.detectAnswer = 'https://example.org/'; });
  await tab.waitForFunction(() => window.decoded.length === 1 || window.lastError, null, {timeout: 8000});
  assert.deepEqual(await box(), small);
  assert.equal(await expand.isVisible(), false);
  await tab.keyboard.press('Escape');
  assert.equal(await tab.evaluate(() => document.getElementById('room').open), false, 'Escape belongs to the dialog again');
});

test('a page that may not use the camera, or whose camera did not open, takes a photo with the system camera', async t => {
  const chooser = async tab => { const [opened] = await Promise.all([tab.waitForEvent('filechooser', {timeout: 5000}), tab.locator('#test-capture').click()]); return opened.element().getAttribute('capture'); };
  // The server's own rule: known before anybody is asked.
  const forbidden = await harness(t, {open: false, headers: {'permissions-policy': 'camera=()'}});
  assert.equal(await forbidden.evaluate(() => window.surface.live()), false);
  assert.equal(await chooser(forbidden), 'environment');
  // Refused when asked: said once. Refused again, the press goes on with a photo; granted meanwhile, it is the live camera.
  const refused = await harness(t, {open: false});
  await refused.evaluate(() => { window.grant = navigator.mediaDevices.getUserMedia; navigator.mediaDevices.getUserMedia = async () => { throw new DOMException('no', 'NotAllowedError'); }; });
  assert.equal(await refused.evaluate(() => window.surface.open().then(() => '', error => error.code)), 'camera_permission');
  assert.equal(await chooser(refused), 'environment');
  await refused.evaluate(() => { navigator.mediaDevices.getUserMedia = window.grant; });
  await refused.locator('#test-capture').click();
  await back(refused, 1);
});
