import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {createRequire} from 'node:module';
import path from 'node:path';
import test from 'node:test';
import {crc32, deflateSync} from 'node:zlib';
import {chromium, webkit} from 'playwright';
import {distantPhoto} from './qr_photo_fixture.mjs';

const qrcode = createRequire(import.meta.url)('../static/qrcode-generator.js');

// The hosted room page allows only its own files, chosen photos and the covers of
// Bilibili and YouTube: no data: pictures and no style attributes in markup. The
// App repeats that policy.
const kotlin = readFileSync('src-tauri/gen/android/app/src/main/java/com/bilikara/app/RemoteBuiltin.kt', 'utf8');
const policy = /isPublic\) mapOf\(\s*"Content-Security-Policy" to "([^"]+)"/.exec(kotlin)[1];
// A deployment may refuse blob: pictures; a photo is then read from the file itself.
const withoutPhotos = policy.replace("img-src 'self' blob: ", "img-src 'self' ");
assert.notEqual(withoutPhotos, policy);
const types = {'.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.png': 'image/png', '.svg': 'image/svg+xml', '.jpg': 'image/jpeg', '.wasm': 'application/wasm'};
const song = {bvid: 'BV1234567890', title: 'Fixture song', cover_url: ''};
const summary = {ok: true, data: {scope: 'device', range: 'all', generated_at: 1765400000, from: 1765000000, to: 1765400000, timezone: 'Asia/Tokyo', utc_offset_minutes: 540,
  counting: {threshold_only: true, merge_pages: true, day_boundary_local: '05:00'}, totals: {plays: 20, distinct_songs: 15, sessions: 3, distinct_singers: 2, unnamed_plays: 0},
  top_songs: [{rank: 1, ...song, owner_name: 'Owner', count: 4, last_played_at: 1765300000, top_singer: 'Singer'}],
  top_tags: [['J-POP', 10], ['Rock', 2]].map(([tag, count], i) => ({rank: i + 1, tag, count, distinct_songs: 2, cover_bvids: [song.bvid], share: count / 20})),
  tag_coverage: 1, tag_unavailable: false, night_owl: {singer: 'Night', latest_local_time: '02:10', latest_at: 1765300000, night_minutes: 130, song, late_night_count: 2},
  karaoke_king: [{rank: 1, singer: 'King', count: 7, distinct_songs: 5, favorite_song: {...song, count: 3}, share: .6}]}};

async function open(t, engine, fail = () => false, hang = () => false, rule = policy) {
  const missing = [], server = createServer((req, res) => {
    const name = new URL(req.url, 'http://fixture').pathname.slice(1), file = path.resolve('static', name);
    if (fail(name)) return res.writeHead(503).end();
    if (hang(name)) return;
    if (name.startsWith('api/')) return name === 'api/stats/summary' ? res.setHeader('Content-Type', 'application/json').end(JSON.stringify(summary)) : res.writeHead(404).end();
    if (!existsSync(file) || !types[path.extname(file)]) { missing.push(name); return res.writeHead(404).end(); }
    if (name === 'remote.html' && !req.url.includes('?open')) res.setHeader('Content-Security-Policy', rule);
    res.setHeader('Content-Type', types[path.extname(file)]).end(readFileSync(file));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => { server.closeAllConnections(); server.close(resolve); }));
  const browser = await engine.launch({headless: true}); t.after(() => browser.close());
  const page = await browser.newPage({viewport: {width: 393, height: 852}});
  await page.addInitScript(() => { window.refused = []; document.addEventListener('securitypolicyviolation', event => refused.push(`${event.effectiveDirective} ${event.blockedURI.slice(0, 40)}`)); });
  await page.goto(`http://127.0.0.1:${server.address().port}/remote.html`);
  return {page, missing};
}

for (const [name, engine] of [['chromium', chromium], ['webkit', webkit]]) {
  test(`${name}: the hosted page's policy leaves statistics, ticks and icons drawn`, {timeout: 60_000}, async t => {
    const {page, missing} = await open(t, engine);
    // Without a Host its button stays hidden, and the sheet closes once that is so.
    await page.evaluate(() => { const entry = document.querySelector('#history-stats-button'); entry.style.setProperty('display', 'block', 'important'); entry.click(); });
    await page.locator('#play-stats .sc--tag').waitFor({state: 'attached'});
    const bars = await page.locator('#play-stats .tag-bars').evaluate(list => [...list.querySelectorAll('.bar-fill')].map(node => Math.round(node.offsetWidth / node.parentElement.offsetWidth * 100)));
    assert.deepEqual(bars, [100, 20]);
    // Without its size an ornament fills the whole poster.
    const ornaments = await page.locator('#play-stats .sc-deco > svg:has(.twinkle)').evaluateAll(nodes => nodes.map(node => node.clientWidth));
    assert.ok(ornaments.length > 3 && ornaments.every(width => width > 0 && width <= 24), ornaments.join());
    await page.evaluate(() => {
      const box = document.createElement('div');
      box.innerHTML = `<label class="selection-option"><input type="checkbox" checked></label><label class="selection-option"><input type="radio" checked></label><select><option>1</option></select>
        ${['queue', 'next', 'link', 'cloud', 'sheet', 'photo', 'search'].map(icon => `<button class="ui-icon ui-icon-${icon}">x</button>`).join('')}`;
      document.querySelector('#play-stats .stats-body').replaceChildren(box);
    });
    await page.waitForLoadState('networkidle');
    assert.deepEqual(await page.evaluate(() => refused), []);
    assert.deepEqual(missing, []);
  });
}

for (const [name, engine] of [['chromium', chromium], ['webkit', webkit]]) {
  test(`${name}: the hosted page shows covers of Bilibili and YouTube, no other host's, and reads any picture it can show`, {timeout: 60_000}, async t => {
    const {page} = await open(t, engine), text = 'http://conn.dolphinstar.cn/Remote?url=http://192.0.2.8:49152&token=fixture&name=bitmap';
    const cover = readFileSync('static/pic/gatcha-dice-blue.png'), asked = [];
    await page.route(url => url.protocol === 'https:', route => { asked.push(new URL(route.request().url()).hostname); return route.fulfill({contentType: 'image/png', body: cover}); });
    const shown = await page.evaluate(() => Promise.all(['i0.hdslb.com', 'i.ytimg.com', 'ytimg.com', 'example.com'].map(host => new Promise(resolve => {
      const image = new Image(); image.onload = () => resolve(image.naturalWidth > 0); image.onerror = () => resolve(false); image.src = `https://${host}/cover.png`;
    }))));
    assert.deepEqual(shown, [true, true, false, false]);
    assert.deepEqual(asked.sort(), ['i.ytimg.com', 'i0.hdslb.com']);
    // The scanner reads no size from a BMP file: only a blob: picture tells it.
    const scan = await scanFile(page, asFile(bitmap(text), 'image/bmp'));
    assert.deepEqual([scan.code, scan.decoded], [null, text]);
    const strict = await open(t, engine, undefined, undefined, withoutPhotos);
    assert.equal((await scanFile(strict.page, asFile(bitmap(text), 'image/bmp'))).code, 'qr_read');
  });

  test(`${name}: a chosen photo is scanned although the page refuses it as a picture`, {timeout: 60_000}, async t => {
    const {page} = await open(t, engine, undefined, undefined, withoutPhotos), text = 'http://conn.dolphinstar.cn/Remote?url=http://192.0.2.8:49152&token=fixture&name=photo';
    const result = await page.evaluate(async text => {
      const code = qrcode(0, 'M'); code.addData(text); code.make();
      const count = code.getModuleCount(), scale = 6, canvas = document.createElement('canvas'), context = canvas.getContext('2d');
      canvas.width = 900; canvas.height = 1200; context.fillStyle = '#fff'; context.fillRect(0, 0, 900, 1200); context.fillStyle = '#000';
      for (let y = 0; y < count; y++) for (let x = 0; x < count; x++) if (code.isDark(y, x)) context.fillRect(200 + x * scale, 300 + y * scale, scale, scale);
      const photo = kind => new Promise(resolve => canvas.toBlob(resolve, kind)).then(blob => new File([blob], 'photo', {type: kind}));
      let decoded = null; const scanner = BilikaraKtvScanner.create({video: document.createElement('video'), onDecode: value => { decoded = value; }, onError() {}});
      const scan = file => scanner.file(file).then(() => null, error => error.code || String(error));
      return {code: await scan(await photo('image/png')), decoded, broken: await scan(new File(['x'], 'photo.png', {type: 'image/png'}))};
    }, text);
    assert.deepEqual(result, {code: null, decoded: text, broken: 'qr_read'});
  });

  test(`${name}: a small code in a long screenshot is looked at closely without blob: pictures too`, {timeout: 60_000}, async t => {
    const {page} = await open(t, engine, undefined, undefined, withoutPhotos), text = 'http://conn.dolphinstar.cn/Remote?url=http://192.0.2.8:49152&token=fixture&name=long';
    const scan = () => page.evaluate(async text => {
      const code = qrcode(0, 'M'); code.addData(text); code.make();
      const count = code.getModuleCount(), scale = 4, canvas = document.createElement('canvas'), context = canvas.getContext('2d');
      canvas.width = 1000; canvas.height = 8000; context.fillStyle = '#fff'; context.fillRect(0, 0, 1000, 8000); context.fillStyle = '#000';
      for (let y = 0; y < count; y++) for (let x = 0; x < count; x++) if (code.isDark(y, x)) context.fillRect(600 + x * scale, 6000 + y * scale, scale, scale);
      const blob = await new Promise(resolve => canvas.toBlob(resolve, 'image/png'));
      let decoded = null; const scanner = BilikaraKtvScanner.create({video: document.createElement('video'), onDecode: value => { decoded = value; }, onError() {}});
      return [await scanner.file(new File([blob], 'long.png', {type: 'image/png'})).then(() => null, error => error.code || String(error)), decoded];
    }, text);
    assert.deepEqual(await scan(), [null, text]);
    // jsQR alone sees it only in the parts cut from the file.
    await page.route('**/zxing-reader.*', route => route.abort());
    assert.deepEqual(await scan(), [null, text]);
  });
}

// A picture of any size at one bit a pixel: a real file of a few kilobytes.
function screenshot(width, height, text, x, y, scale) {
  const code = qrcode(0, 'M'); code.addData(text); code.make();
  const count = code.getModuleCount(), line = Math.ceil(width / 8) + 1, rows = Buffer.alloc(line * height, 0xff);
  for (let row = 0; row < height; row++) rows[row * line] = 0;
  for (let row = 0; row < count * scale; row++) for (let column = 0; column < count * scale; column++)
    if (code.isDark(Math.floor(row / scale), Math.floor(column / scale))) rows[(y + row) * line + 1 + (x + column >> 3)] &= ~(0x80 >> (x + column & 7));
  const word = value => { const bytes = Buffer.alloc(4); bytes.writeUInt32BE(value >>> 0); return bytes; };
  const chunk = (kind, data) => { const body = Buffer.concat([Buffer.from(kind), data]); return Buffer.concat([word(data.length), body, word(crc32(body))]); };
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', Buffer.concat([word(width), word(height), Buffer.from([1, 0, 0, 0, 0])])), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))]);
}
// The code alone as an uncompressed 24-bit bitmap, whose rows run upwards.
function bitmap(text) {
  const code = qrcode(0, 'M'); code.addData(text); code.make();
  const count = code.getModuleCount(), scale = 6, size = (count + 8) * scale, line = Math.ceil(size * 3 / 4) * 4, bytes = Buffer.alloc(54 + line * size, 0xff);
  bytes.fill(0, 0, 54); bytes.write('BM'); bytes.writeUInt32LE(bytes.length, 2); bytes.writeUInt32LE(54, 10); bytes.writeUInt32LE(40, 14);
  bytes.writeInt32LE(size, 18); bytes.writeInt32LE(size, 22); bytes.writeUInt16LE(1, 26); bytes.writeUInt16LE(24, 28); bytes.writeUInt32LE(line * size, 34);
  for (let row = 0; row < count * scale; row++) for (let column = 0; column < count * scale; column++) {
    const at = 54 + (size - 1 - row - 4 * scale) * line + (column + 4 * scale) * 3;
    if (code.isDark(Math.floor(row / scale), Math.floor(column / scale))) bytes.fill(0, at, at + 3);
  }
  return bytes;
}
// Files that end after the header stating their size.
function headers(width, height) {
  const webp = (kind, write) => { const bytes = Buffer.alloc(32); bytes.write('RIFF'); bytes.write(`WEBP${kind}`, 8); write(bytes); return [bytes, 'image/webp']; };
  return [
    [Buffer.from([255, 216, 255, 224, 0, 4, 0, 0, 255, 194, 0, 8, 8, height >> 8, height & 255, width >> 8, width & 255, 1]), 'image/jpeg'],
    webp('VP8 ', bytes => { bytes.writeUInt16LE(width, 26); bytes.writeUInt16LE(height, 28); }),
    webp('VP8L', bytes => bytes.writeUInt32LE(((height - 1) * 0x4000 + width - 1) >>> 0, 21)),
    webp('VP8X', bytes => { bytes.writeUIntLE(width - 1, 24, 3); bytes.writeUIntLE(height - 1, 27, 3); }),
  ].map(([bytes, type]) => asFile(bytes, type));
}
// Scans one file and notes how often it was decoded and the size of every picture that gave.
const scanFile = (page, make) => page.evaluate(`(async () => {
  const file = await (${make}), decode = window.createImageBitmap, sizes = []; let tries = 0;
  window.createImageBitmap = async (...args) => { tries++; const bitmap = await decode.apply(window, args); sizes.push([bitmap.width, bitmap.height]); return bitmap; };
  let decoded = null; const scanner = BilikaraKtvScanner.create({video: document.createElement('video'), onDecode: value => { decoded = value; }, onError() {}});
  try { return {code: await scanner.file(file).then(() => null, error => error.code || String(error)), decoded, sizes, tries}; } finally { window.createImageBitmap = decode; }
})()`);
const asFile = (bytes, type) => `new File([Uint8Array.from(atob(${JSON.stringify(bytes.toString('base64'))}), c => c.charCodeAt(0))], 'photo', {type: ${JSON.stringify(type)}})`;

for (const [name, engine] of [['chromium', chromium], ['webkit', webkit]]) {
  const text = 'http://conn.dolphinstar.cn/Remote?url=http://192.0.2.8:49152&token=fixture&name=large';
  test(`${name}: a very large photo is decoded no larger without blob: pictures than on an open page`, {timeout: 90_000}, async t => {
    const {page} = await open(t, engine, undefined, undefined, withoutPhotos), files = [[7300, 5500], [9000, 6500]].map(([width, height]) => asFile(screenshot(width, height, text, 4800, 3000, 9), 'image/png'));
    const scans = async () => { const results = []; for (const file of files) results.push(await scanFile(page, file)); return results; };
    const hosted = await scans();
    assert.deepEqual([hosted[0].code, hosted[0].decoded], [null, text]);
    assert.ok(hosted[0].sizes.length && hosted[0].sizes.every(([width, height]) => width * height <= 16_000_000), JSON.stringify(hosted[0].sizes));
    assert.deepEqual(hosted[1], {code: 'qr_too_large', decoded: null, sizes: [], tries: 0});
    // The header alone decides: one row of pixels more and no file is decoded.
    for (const [height, tried] of [[7142, true], [7143, false]]) for (const file of headers(7000, height))
      assert.equal((await scanFile(page, file)).tries > 0, tried, `${height} ${file.slice(-60)}`);
    await page.goto(`${page.url()}?open`);
    assert.deepEqual(await scans(), hosted);
  });

  test(`${name}: a small code in a phone's photo, and a photo turned by the camera, are read without blob: pictures`, {timeout: 90_000}, async t => {
    const {page} = await open(t, engine, undefined, undefined, withoutPhotos);
    const small = await scanFile(page, `(${distantPhoto})(${JSON.stringify({codes: [{text, x: .5, y: .42, module: 3}]})})`);
    assert.deepEqual([small.code, small.decoded, small.sizes], [null, text, [[3024, 4032]]]);
    // Held upright: the file is wide and its note asks for a quarter turn.
    const turned = await scanFile(page, `(async () => {
      const file = await (${distantPhoto})(${JSON.stringify({codes: [{text, x: .5, y: .42, module: 6}], width: 5000, height: 3600})});
      const note = [255, 225, 0, 34, 69, 120, 105, 102, 0, 0, 77, 77, 0, 42, 0, 0, 0, 8, 0, 1, 1, 18, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0];
      return new File([file.slice(0, 2), new Uint8Array(note), file.slice(2)], 'photo.jpg', {type: 'image/jpeg'});
    })()`);
    assert.deepEqual([turned.code, turned.decoded], [null, text]);
    assert.equal(turned.sizes.length, 1);
    const [[width, height]] = turned.sizes;
    assert.ok(width * height <= 16_000_000 && Math.abs(width / height - 3600 / 5000) < .01, `${width}x${height}`);
  });
}

test('a page refused storage still opens the room it was sent to', {timeout: 30_000}, async t => {
  const {page} = await open(t, chromium);
  await page.addInitScript(() => Object.defineProperty(window, 'localStorage', {get() { throw new DOMException('refused', 'SecurityError'); }}));
  await page.goto(page.url() + `#room=${'a'.repeat(27)}&join=${'b'.repeat(43)}`); await page.reload();
  await page.locator('#internet-join-password').waitFor({state: 'visible', timeout: 10_000});
  assert.equal(await page.evaluate(() => BilikaraRemoteTransport.mode), 'internet');
});

test('a word list lost on the way is asked for again before the page speaks', {timeout: 30_000}, async t => {
  let left = 2;
  const {page} = await open(t, chromium, name => name === 'i18n.json' && left-- > 0);
  const keys = () => page.evaluate(() => [...document.querySelectorAll('[data-i18n]')].filter(node => node.textContent.trim() === node.dataset.i18n).map(node => node.dataset.i18n));
  await page.waitForFunction(() => state.translationsLoaded, null, {timeout: 10_000});
  assert.deepEqual(await keys(), []);
  assert.equal(await page.evaluate(() => t('request.submit')), '点歌');
});

test('a word list that never answers does not hold the page, and is asked for less and less often', {timeout: 60_000}, async t => {
  let hang = true;
  const asked = [], {page} = await open(t, chromium, () => false, name => name === 'i18n.json' && (asked.push(1), hang));
  await page.waitForFunction(() => state.translationsLoaded, null, {timeout: 30_000});
  assert.equal(asked.length, 3);
  const waits = await page.evaluate(async () => {
    const waits = [], later = window.setTimeout; let next = null;
    window.setTimeout = (run, wait) => String(run).includes('loadTranslations') ? (waits.push(wait), next = run, 0) : later(run, wait === 1000 || wait === 2000 ? 1 : wait);
    window.fetch = async () => { throw new TypeError('offline'); };
    await loadTranslations(); for (let i = 0; i < 6; i++) { next(); await new Promise(resolve => later(resolve, 60)); }
    return waits;
  });
  assert.deepEqual(waits, [5000, 10000, 20000, 40000, 60000, 60000, 60000]);
});

test('no style the Remote loads carries its pictures inline', () => {
  for (const [, file] of readFileSync('static/remote.html', 'utf8').matchAll(/<link rel="stylesheet" href="\/([^"]+)"/g))
    assert.equal(/url\(\s*["']?data:/.test(readFileSync(path.join('static', file), 'utf8')), false, file);
});
