// Category cover titles share one Host definition: the label sits at the lower
// left over a soft scrim in white with a soft shadow and no outline, on the
// desktop Host and the native alpha phone Host alike, in every theme. Type
// sizes stay with their owners. The Remote keeps its own frosted title pill.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const hostBinary = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY;
const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !(hostBinary && alphaBinary)
  && 'Set BILIKARA_TEST_NATIVE_HOST_BINARY and BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
let desktop, alpha;
before(async () => {
  if (skip) return;
  desktop = hostBinary || await buildNativeHost();
  alpha = alphaBinary || await buildNativeAlpha();
}, {timeout: 300000});

const THEMES = ['light', 'dark', 'blue'];

export async function openCategoryHome(t, kind, {width, height}) {
  const isAlpha = kind !== 'desktop', remote = kind === 'remote';
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Category covers '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(isAlpha ? alpha : desktop, home, isAlpha
    ? [home, path.join(root, 'static')]
    : ['--headless', '--port', '0', '--data-dir', path.join(home, 'data'), '--static-dir', path.join(root, 'static')],
  isolatedEnvironment(home), isAlpha);
  await host.api('/api/session-users/add', {name: '小夏'});
  browser = await chromium.launch({headless: true});
  const context = await browser.newContext({viewport: {width, height}, hasTouch: isAlpha, reducedMotion: 'reduce'});
  if (!remote) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  if (kind === 'phone') await context.addInitScript(() => {
    window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter', 'exit'].includes(raw)) return;
      const {id} = JSON.parse(raw);
      queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
    }};
  });
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  if (remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: '小夏', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    await page.evaluate(() => { state.eventSource?.close(); setLanguage('zh'); });
    await page.locator('[data-remote-request-view="discover"]:visible').click();
    await page.locator('[data-remote-discover-mode="categories"]:visible').click();
  } else {
    await page.evaluate(() => { fetchState = async () => false; state.eventSource?.close(); setLanguage('zh'); });
    if (kind === 'phone') await page.locator('[data-android-page="request"]').click();
    else await page.locator('[data-host-workspace="request"]').click();
    await page.locator('[data-request-view="discover"]:visible').click();
    await page.locator('[data-discover-mode="categories"]:visible').click();
  }
  await page.locator('[data-category-browser-grid] .category-browser-card:visible').first().waitFor();
  await page.evaluate(() => document.fonts.ready);
  return page;
}

// Rendered geometry and paint of each visible cover title, relative to its card.
const covers = page => page.evaluate(() => [...document.querySelectorAll('[data-category-browser-grid] .category-browser-card')]
  .filter(card => card.getClientRects().length).map(card => {
    const name = card.querySelector('.category-browser-card-name'), style = getComputedStyle(name);
    const scrim = getComputedStyle(card.querySelector('.category-browser-card-media'), '::after');
    const box = card.getBoundingClientRect(), range = document.createRange();
    range.selectNodeContents(name);
    const lines = [...range.getClientRects()].filter(rect => rect.width);
    const text = {left: Math.min(...lines.map(r => r.left)), right: Math.max(...lines.map(r => r.right)),
      top: Math.min(...lines.map(r => r.top)), bottom: Math.max(...lines.map(r => r.bottom))};
    return {
      title: name.textContent, card: {left: box.left, top: box.top, width: box.width, height: box.height},
      inset: {left: text.left - box.left, bottom: box.bottom - text.bottom},
      center: {x: (text.left + text.right) / 2 - box.left, y: (text.top + text.bottom) / 2 - box.top},
      padding: {left: parseFloat(style.paddingLeft), bottom: parseFloat(style.paddingBottom)},
      align: style.textAlign, color: style.color, stroke: style.webkitTextStrokeWidth, shadow: style.textShadow,
      font: {size: parseFloat(style.fontSize), weight: style.fontWeight, family: style.fontFamily},
      scrim: {content: scrim.content, image: scrim.backgroundImage, position: scrim.position,
        inset: [scrim.top, scrim.right, scrim.bottom, scrim.left]},
      // The desktop owner sizes the title with clamp(18px, 13cqi, 34px); a probe
      // in the same card container resolves that declaration for comparison.
      ownerSize: (() => {
        const probe = document.createElement('span');
        probe.style.cssText = 'position:absolute;font-size:clamp(18px, 13cqi, 34px)';
        card.append(probe);
        const size = parseFloat(getComputedStyle(probe).fontSize);
        probe.remove();
        return size;
      })(),
    };
  }));

function assertLowerLeft(list, detail) {
  assert.ok(list.length >= 4, detail);
  for (const cover of list) {
    const info = `${detail} ${JSON.stringify(cover)}`;
    // The text block starts at the content edge on the left and ends at it at
    // the bottom: the same lower-left anchor wherever the card is drawn.
    assert.ok(Math.abs(cover.inset.left - cover.padding.left) <= 1, info);
    // The last line box ends at the bottom content edge; its glyph box sits
    // above that by at most the half-leading of a normal line height.
    const below = cover.inset.bottom - cover.padding.bottom;
    assert.ok(below >= -0.5 && below <= cover.font.size * 0.2, info);
    assert.ok(cover.center.x < cover.card.width / 2 && cover.center.y > cover.card.height / 2, info);
    assert.equal(cover.align, 'left', info);
    assert.equal(cover.color, 'rgb(255, 255, 255)', info);
    assert.equal(cover.stroke, '0px', info);
    assert.match(cover.shadow, /^rgba\(0, 0, 0, 0\.45\) 0px 1px 8px/, info);
    assert.equal(cover.scrim.content, '""', info);
    assert.equal(cover.scrim.position, 'absolute', info);
    assert.deepEqual(cover.scrim.inset, ['0px', '0px', '0px', '0px'], info);
    assert.equal(cover.scrim.image, 'linear-gradient(rgba(0, 0, 0, 0) 40%, rgba(10, 6, 16, 0.7))', info);
    assert.equal(cover.font.weight, '700', 'the bold of the text table');
  }
}

test('desktop and phone Host category covers share the lower-left title over a scrim in every theme', {skip, timeout: 180000}, async t => {
  const desk = await openCategoryHome(t, 'desktop', {width: 1440, height: 900});
  const phone = await openCategoryHome(t, 'phone', {width: 390, height: 844});
  for (const theme of THEMES) {
    for (const page of [desk, phone]) await page.evaluate(theme => applyTheme(theme), theme);
    const [d, p] = [await covers(desk), await covers(phone)];
    assertLowerLeft(d, `desktop ${theme}`);
    assertLowerLeft(p, `phone ${theme}`);
    // One definition: paint and anchor match across layouts.
    for (const key of ['align', 'color', 'stroke', 'shadow']) assert.equal(p[0][key], d[0][key], `${theme} ${key}`);
    assert.deepEqual(p[0].scrim, d[0].scrim, theme);
    assert.equal(p[0].font.family, d[0].font.family, theme);
    // Type sizes stay with their owners: phone 20px, desktop clamp(18px, 13cqi, 34px).
    for (const cover of p) assert.equal(cover.font.size, 20, `phone ${theme} font size`);
    for (const cover of d) assert.ok(Math.abs(cover.font.size - cover.ownerSize) <= 0.01, `desktop ${theme} ${JSON.stringify([cover.font, cover.ownerSize])}`);
  }
  // The phone keeps its two-column, at-least-three-row 16:9 pages.
  const p = await covers(phone);
  assert.equal(new Set(p.map(cover => Math.round(cover.card.left))).size, 2, JSON.stringify(p.map(c => c.card)));
  assert.ok(new Set(p.map(cover => Math.round(cover.card.top))).size >= 3, JSON.stringify(p.map(c => c.card)));
  for (const cover of p) assert.ok(Math.abs(cover.card.width / cover.card.height - 16 / 9) < 0.02, JSON.stringify(cover.card));
});

test('Remote category covers keep their title pill without an outline', {skip, timeout: 120000}, async t => {
  const page = await openCategoryHome(t, 'remote', {width: 390, height: 844});
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const list = await covers(page);
    assert.ok(list.length >= 4, theme);
    for (const cover of list) {
      assert.equal(cover.stroke, '0px', `${theme} ${cover.title}`);
      assert.equal(cover.scrim.content, 'none', `${theme} the pill needs no scrim`);
    }
  }
});

test('Japanese category names wrap between words on every cover', {skip, timeout: 180000}, async t => {
  const messages = JSON.parse(readFileSync(path.join(root, 'static/i18n.json'), 'utf8')).languages.ja;
  const names = Object.entries(messages).filter(([key]) => key.startsWith('search.category.')).map(([, name]) => name);
  assert.ok(names.length >= 40, `${names.length} Japanese names`);
  const pages = await Promise.all([
    openCategoryHome(t, 'desktop', {width: 1440, height: 900}),
    openCategoryHome(t, 'phone', {width: 360, height: 780}),
    openCategoryHome(t, 'remote', {width: 360, height: 780}),
  ]);
  for (const [index, page] of pages.entries()) {
    // Every name in a real cover's own box, whichever page it belongs to.
    const broken = await page.evaluate(names => {
      setLanguage('ja');
      const label = [...document.querySelectorAll('[data-category-browser-grid] .category-browser-card-name')].find(name => name.getClientRects().length);
      return names.flatMap(name => {
        label.textContent = name;
        const node = label.firstChild, range = document.createRange(), lines = [];
        let top = null;
        for (let at = 0; at < node.length; at++) {
          range.setStart(node, at); range.setEnd(node, at + 1);
          const box = range.getClientRects()[0];
          if (!box?.width) continue;
          if (top === null || box.top > top + box.height / 2) { lines.push(''); top = box.top; }
          lines[lines.length - 1] += node.data[at];
        }
        const words = name.split(/[\s\u200b]|(?<=！)/).filter(Boolean);
        return lines.length > 1 && lines.some(line => !words.some(word => line.startsWith(word))) ? [lines.join('|')] : [];
      });
    }, names);
    assert.deepEqual(broken, [], ['desktop', 'phone', 'Remote'][index]);
  }
});
