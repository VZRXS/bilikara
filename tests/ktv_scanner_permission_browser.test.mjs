// Rendered geometry and busy behavior of the scanner's camera-settings entry on
// the Android Host, with the production scanner, shared surfaces and real copy.
// The permission bridge is a page fixture: the Android Activity side is covered
// by the Gradle JVM/instrumented tests and the emulator smoke.
import assert from 'node:assert/strict';
import test from 'node:test';
import {createServer} from 'node:http';
import {readFileSync} from 'node:fs';
import {chromium} from 'playwright';

const asset = name => readFileSync(new URL(`../static/${name}`, import.meta.url));
const {languages} = JSON.parse(readFileSync(new URL('../static/i18n.json', import.meta.url), 'utf8'));
const page = language => `<!doctype html><html lang="${language}" data-native-host="true" data-host-platform="android">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<link rel="stylesheet" href="/styles.css"><link rel="stylesheet" href="/ui-surfaces.css"><link rel="stylesheet" href="/cast-ui.css"></head>
<body style="margin:0;padding:14px"><div id="ktv-host-scan-view"></div>
<script>
  window.cameraState = "blocked"; window.settingsOpened = 0;
  window.BilikaraAndroidPlatform = {
    requestCameraPermission: async () => ({state: window.cameraState}),
    openAppSettings: () => new Promise(resolve => { window.settingsOpened++; window.releaseSettings = resolve; }),
  };
</script>
<script src="/qrcode-generator.js"></script><script src="/qr-decoder.js"></script><script src="/ktv-scanner.js"></script>
<script>
  const copy = ${JSON.stringify(Object.fromEntries(Object.entries(languages).map(([lang, strings]) =>
    [lang, Object.fromEntries(Object.entries(strings).filter(([key]) => key.startsWith('ktv.') || key === 'cast.import'))])))};
  window.surface = BilikaraKtvScanner.surface({root: document.getElementById("ktv-host-scan-view"), prefix: "ktv-host",
    translate: key => copy["${language}"][key] || key, onDecode() {}, onError: error => { window.lastError = error.code; },
    onCamera() {}, onFile() {}});
</script></body></html>`;

test('a blocked camera shows a fitted, busy-guarded settings entry beside the gallery action', async t => {
  const http = createServer((request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    const language = new URL(request.url, 'http://localhost').searchParams.get('lang');
    if (path === '/') { response.writeHead(200, {'content-type': 'text/html; charset=utf-8'}).end(page(language)); return; }
    // Production assets only (styles.css imports its palette), never paths outside static/.
    if (!/^\/[a-z0-9-]+\.(css|js)$/.test(path)) { response.writeHead(404).end(); return; }
    let body;
    try { body = asset(path.slice(1)); } catch { response.writeHead(404).end(); return; }
    response.writeHead(200, {'content-type': path.endsWith('.css') ? 'text/css' : 'text/javascript', 'cache-control': 'no-store'}).end(body);
  });
  await new Promise(resolve => http.listen(0, '127.0.0.1', resolve));
  const browser = await chromium.launch();
  t.after(async () => { await browser.close(); http.closeAllConnections(); await new Promise(resolve => http.close(resolve)); });
  for (const language of ['zh', 'en', 'ja']) for (const width of [320, 360, 412]) {
    const context = await browser.newContext({viewport: {width, height: 720}, hasTouch: true, isMobile: true});
    const tab = await context.newPage();
    await tab.goto(`http://127.0.0.1:${http.address().port}/?lang=${language}`);
    const label = `${language} ${width}px`;
    assert.equal(await tab.locator('#ktv-host-camera-settings').isVisible(), false, `${label}: hidden before a blocked result`);
    assert.equal(await tab.evaluate(() => surface.open().then(() => 'opened', error => error.code)), 'camera_blocked', label);
    const settings = tab.locator('#ktv-host-camera-settings');
    assert.equal(await settings.isVisible(), true, `${label}: shown for a blocked camera`);
    assert.equal(await settings.textContent(), languages[language]['ktv.cameraSettings']);
    const geometry = await tab.evaluate(() => {
      const box = node => { const r = node.getBoundingClientRect(); return {left: r.left, right: r.right, top: r.top, bottom: r.bottom, width: r.width, height: r.height}; };
      const settings = document.getElementById('ktv-host-camera-settings'), style = getComputedStyle(settings);
      return {view: box(document.getElementById('ktv-host-scan-view')), settings: box(settings),
        gallery: box(document.querySelector('.ktv-scan-gallery')), fontSize: style.fontSize, fontWeight: style.fontWeight,
        radius: style.borderTopLeftRadius, overflow: settings.scrollWidth > settings.clientWidth};
    });
    const {view, settings: button, gallery} = geometry;
    assert.ok(button.height >= 44, `${label}: 44px control height (${button.height})`);
    assert.equal(geometry.fontSize, '16px'); assert.equal(geometry.fontWeight, '400'); assert.equal(geometry.radius, '14px');
    assert.ok(Math.abs(button.left - view.left - 12) <= 0.5 && Math.abs(view.bottom - button.bottom - 12) <= 0.5, `${label}: 12px insets`);
    assert.ok(Math.abs(button.bottom - gallery.bottom) <= 0.5, `${label}: shares the gallery action's bottom edge`);
    assert.ok(gallery.left - button.right >= 8, `${label}: at least 8px clear of the gallery action (${gallery.left - button.right})`);
    assert.ok(button.top >= view.top && button.right <= view.right, `${label}: inside the scanner`);
    assert.equal(geometry.overflow, false, `${label}: label is not clipped`);
    // Keyboard focus paints a 1px ring in the control's own ink, inside its white fill.
    await tab.locator('.ktv-scan-gallery').focus();await tab.keyboard.press('Tab');
    assert.equal(await tab.evaluate(() => document.activeElement.id), 'ktv-host-camera-settings', `${label}: keyboard order after the gallery`);
    assert.deepEqual(await settings.evaluate(node => { const style = getComputedStyle(node); return [style.outlineStyle, style.outlineWidth, style.outlineOffset, style.outlineColor === style.color]; }), ['solid', '1px', '-4px', true]);
    // §5.2: busy while the native settings request is pending; duplicates are rejected.
    await settings.click();
    assert.deepEqual(await settings.evaluate(node => [node.disabled, node.getAttribute('aria-busy')]), [true, 'true']);
    await settings.click({force: true});
    assert.equal(await tab.evaluate(() => window.settingsOpened), 1);
    await tab.evaluate(() => window.releaseSettings());
    await tab.waitForFunction(() => !document.getElementById('ktv-host-camera-settings').disabled);
    assert.equal(await settings.getAttribute('aria-busy'), null);
    // A refusal that can still be asked again keeps only the system request path.
    assert.equal(await tab.evaluate(() => { window.cameraState = 'denied'; return surface.open().then(() => 'opened', error => error.code); }), 'camera_denied');
    assert.equal(await settings.isVisible(), false, `${label}: no settings entry for a repeatable refusal`);
    await context.close();
  }
});
