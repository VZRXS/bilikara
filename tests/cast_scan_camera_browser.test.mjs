// The mobile Host's device dialog (production DOM, cast-ui.js and the real
// scanner surface; the camera is a canvas stream). The camera runs only while the
// scan view is in sight: the device list or anything that pushes the view out of
// the panel stops it, and it comes back when the scan view does.
// Every stream the fixture hands out is counted, never two live at once.
// Every other scan entry (browser and App Remote, Remote rescan, the in-app
// Remote modes) mounts the same surface; the last test keeps it that way.
import assert from 'node:assert/strict';
import test from 'node:test';
import {readdirSync} from 'node:fs';
import {openManage, read} from './cast_browser_support.mjs';

const cameras = page => page.evaluate(() => {
  const tracks = (window.fixtureCameraStreams || []).flatMap(stream => stream.getTracks());
  const video = document.getElementById('ktv-host-camera-preview'), latest = (window.fixtureCameraStreams || []).at(-1);
  // bound: the preview shows the newest stream and that stream is live.
  return {calls: window.fixtureCameraCalls, live: tracks.filter(track => track.readyState === 'live').length,
    shown: !video.hidden, bound: Boolean(latest) && video.srcObject === latest && latest.getTracks().every(track => track.readyState === 'live')};
});
const liveCount = (page, live) => page.waitForFunction(live => (window.fixtureCameraStreams || []).flatMap(s => s.getTracks()).filter(t => t.readyState === 'live').length === live, live, {timeout: 3000});
const rows = count => Array.from({length: count}, (_, index) => ({device_key: `room-${index}`, label: `Room ${index + 1}`, preferences_persisted: true}));
// Records the most cameras live at once while the test runs.
const trackMaximum = page => page.evaluate(() => {
  window.maxLive = 0;
  const sample = () => { const live = (window.fixtureCameraStreams || []).flatMap(s => s.getTracks()).filter(t => t.readyState === 'live').length; window.maxLive = Math.max(window.maxLive, live); requestAnimationFrame(sample); };
  sample();
});
const setBackground = (page, value) => page.evaluate(value => {
  Object.defineProperty(document, 'hidden', {configurable: true, get: () => value});
  document.dispatchEvent(new Event('visibilitychange'));
}, value);

test('the camera stops when the scan view leaves the panel or the device list takes its place', async t => {
  // A tall phone first, so the scanner opened with the panel is on screen.
  const page = await openManage(t, {platform: 'android', width: 390, height: 2400, realScanner: true});
  await trackMaximum(page);
  await page.evaluate(() => fixture.update({cast: {renderers: []}}));
  await liveCount(page, 1);
  assert.deepEqual(await cameras(page), {calls: 1, live: 1, shown: true, bound: true});
  // Something tall above it on an ordinary phone height: the scan view now
  // sits below the panel's visible area.
  await page.setViewportSize({width: 390, height: 760});
  await page.evaluate(() => {
    const tall = document.createElement('div');tall.style.height = '900px';tall.id = 'tall';
    document.getElementById('ktv-host-local-scan').before(tall);
  });
  const out = await page.locator('#ktv-host-scan-view').evaluate(node => {
    const box = node.getBoundingClientRect(), panel = node.closest('.cast-body')?.getBoundingClientRect() || {bottom: innerHeight};
    return box.top >= Math.min(panel.bottom, innerHeight);
  });
  assert.equal(out, true, 'the scan view is below the visible panel');
  await liveCount(page, 0);
  assert.deepEqual(await cameras(page), {calls: 1, live: 0, shown: false, bound: false});
  // Scrolling down to it asks for the camera again through its capture action.
  await page.locator('#ktv-host-scan-view').scrollIntoViewIfNeeded();
  await liveCount(page, 1);
  assert.deepEqual(await cameras(page), {calls: 2, live: 1, shown: true, bound: true});
  // The panel's own background handler pauses the camera; returning while the
  // view is shown asks once more.
  await setBackground(page, true);
  await liveCount(page, 0);
  await setBackground(page, false);
  await liveCount(page, 1);
  await page.waitForFunction(() => document.getElementById('ktv-host-camera-preview').srcObject === window.fixtureCameraStreams.at(-1));
  assert.deepEqual(await cameras(page), {calls: 3, live: 1, shown: true, bound: true});
  // The device list replaces the scan view and lets the camera go.
  await page.evaluate(devices => { document.getElementById('tall').remove(); fixture.update({cast: {renderers: devices}}); }, rows(6));
  await page.locator('#cast-view-devices').click();
  await liveCount(page, 0);
  assert.equal(await page.locator('#ktv-host-scan-view').isVisible(), false);
  assert.equal(await page.locator('[data-cast-device]').count(), 6);
  await page.locator('#cast-view-scan').click();
  await liveCount(page, 1);
  await page.waitForFunction(() => document.getElementById('ktv-host-camera-preview').srcObject === window.fixtureCameraStreams.at(-1));
  assert.deepEqual(await cameras(page), {calls: 4, live: 1, shown: true, bound: true});
  // Closing the panel stops it for good, also across a background exit.
  await setBackground(page, true);
  await liveCount(page, 0);
  await page.locator('#cast-close').click({force: true});
  await page.waitForFunction(() => document.getElementById('cast-modal').classList.contains('hidden'));
  await setBackground(page, false);
  await page.waitForTimeout(400);
  assert.deepEqual(await cameras(page), {calls: 4, live: 0, shown: false, bound: false});
  // Managing a listed room opens the list and does not ask for the camera.
  await page.evaluate(() => fixture.update({cast_connection: {room_name: 'Living room'}}));
  await page.locator('#cast-output-manage').evaluate(button => button.click());
  await page.waitForFunction(() => !document.getElementById('cast-modal').classList.contains('hidden'));
  await page.waitForTimeout(400);
  assert.equal(await page.locator('#cast-view-devices').getAttribute('aria-selected'), 'true');
  assert.equal(await page.locator('#ktv-host-scan-view').isVisible(), false);
  assert.deepEqual(await cameras(page), {calls: 4, live: 0, shown: false, bound: false});
  assert.ok(await page.evaluate(() => window.maxLive) <= 1, 'never two live cameras at once');
});

test('a retained room allows a manual camera scan during a network wait', async t => {
  const page = await openManage(t, {platform:'android', width:390, height:800, realScanner:true});
  await page.locator('#cast-close').click({force:true});
  await liveCount(page, 0);
  await page.evaluate(() => fixture.update({
    cast_connection:{room_name:'Living room',connected:false},
    cast:{phase:'waiting_network',busy:false,renderers:[],waiting_network:{remaining_ms:600000}}
  }));
  await page.locator('#cast-open').click();
  const view = page.locator('#ktv-host-scan-view');
  assert.equal(await view.isVisible(),false,'a waiting connection is managed in the list');
  assert.equal((await cameras(page)).live,0);
  await page.locator('#cast-view-scan').click();
  assert.ok(await view.isVisible());
  await liveCount(page,1);
  assert.deepEqual(await page.evaluate(() => fixture.calls),[]);
});

test('only the shared scanner surface opens the camera', () => {
  const sources = readdirSync(new URL('../static/', import.meta.url)).filter(name => name.endsWith('.js'));
  // Direct camera requests, and the scanner's internal factory used elsewhere.
  assert.deepEqual(sources.filter(name => /getUserMedia\s*\(/.test(read(name))), ['ktv-scanner.js']);
  assert.deepEqual(sources.filter(name => name !== 'ktv-scanner.js' && /BilikaraKtvScanner\.create\b/.test(read(name))), []);
  for (const name of ['cast-ui.js', 'ktv-remote.js', 'remote.js', 'android-remote-mode.js', 'ios-remote-mode.js'])
    assert.match(read(name), /BilikaraKtvScanner\.surface\(/, `${name} mounts the shared surface`);
});
