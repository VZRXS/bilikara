// Tools & Devices cards on the real desktop Host follow upstream's compact
// output cards (5fcb0685): no line-art figures, a 7px block inset on the cast
// card, both group headings the same distance above their cards, even group
// spacing, and one settings role for the switch labels. The phone Host keeps
// its own grouped layout, also without figures.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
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

export async function openTools(t, kind, {width, height}) {
  const isAlpha = kind === 'phone';
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Tools devices '));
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
  browser = await chromium.launch({headless: true});
  const context = await browser.newContext({viewport: {width, height}, hasTouch: isAlpha, reducedMotion: 'reduce'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  if (isAlpha) await context.addInitScript(() => {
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
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  await page.evaluate(() => { fetchState = async () => false; state.eventSource?.close(); setLanguage('zh'); });
  await page.locator(isAlpha ? '[data-android-page="my"]' : '#work-rail-tools').click();
  // Both groups and the same-SSID switch row are capability gated; show them as
  // on a desktop with a cast companion and Wi-Fi switching.
  await page.evaluate(desktop => {
    for (const id of ['purek-settings', 'ear-monitor-host-settings']) document.getElementById(id).hidden = false;
    if (desktop) document.getElementById('cast-wifi-settings').hidden = false;
  }, !isAlpha);
  return page;
}

// The cast card's block insets and the number of line-art figures left.
const cards = page => page.evaluate(() => {
  const card = document.querySelector('.purek-settings-card'), style = getComputedStyle(card);
  return {figures: document.querySelectorAll('.output-route-figure').length,
    padding: [style.paddingTop, style.paddingBottom], height: card.getBoundingClientRect().height};
});

const groups = page => page.evaluate(() => {
  const sections = ['purek-settings', 'ear-monitor-host-settings'].map(id => document.getElementById(id));
  const [cast, ear] = sections.map(section => ({
    section: section.getBoundingClientRect(),
    title: section.querySelector('h3').getBoundingClientRect(),
    card: section.querySelector('.settings-section-card').getBoundingClientRect(),
  }));
  const role = node => { const s = getComputedStyle(node); return [s.fontSize, s.fontWeight, s.fontFamily, s.color, s.lineHeight]; };
  return {
    titleToCard: [cast.card.top - cast.title.bottom, ear.card.top - ear.title.bottom],
    between: ear.section.top - cast.section.bottom,
    rowGap: parseFloat(getComputedStyle(sections[0].parentElement).rowGap),
    labels: ['#cast-wifi-label', '#ear-monitor-host-label', '[data-media-output="settings"] .media-output-targets']
      .map(selector => role(document.querySelector(selector))),
  };
});

for (const width of [900, 700]) {
  test(`desktop ${width}px Tools & Devices cards keep upstream's compact insets and even group spacing`, {skip, timeout: 180000}, async t => {
    const page = await openTools(t, 'desktop', {width, height: 1000});
    for (const theme of THEMES) {
      await page.evaluate(theme => applyTheme(theme), theme);
      const card = await cards(page), detail = `${width} ${theme} ${JSON.stringify(card)}`;
      assert.equal(card.figures, 0, detail);
      assert.deepEqual(card.padding, ['7px', '7px'], detail);
      assert.ok(card.height >= 44, detail);
      const spacing = await groups(page), info = `${width} ${theme} ${JSON.stringify(spacing)}`;
      assert.ok(Math.abs(spacing.titleToCard[0] - spacing.titleToCard[1]) <= 1, info);
      assert.ok(Math.abs(spacing.between - spacing.rowGap) <= 1, info);
      // Every switch label uses the same settings label role; fonts are unchanged.
      assert.deepEqual(spacing.labels[1], spacing.labels[0], info);
      assert.deepEqual(spacing.labels[2], spacing.labels[0], info);
      assert.deepEqual(spacing.labels[0].slice(0, 2), ['12px', '700'], info);
    }
    // A connected room adds its name and Manage row; the card keeps its insets.
    await page.evaluate(() => {
      // As purek-room.js paints a connected desktop room: name plus Manage.
      document.getElementById('purek-output').hidden = false;
      document.getElementById('purek-output-name').textContent = '客厅电视';
      document.getElementById('purek-output-manage').hidden = false;
    });
    const connected = await cards(page);
    assert.ok(await page.locator('#purek-output').isVisible());
    assert.deepEqual(connected.padding, ['7px', '7px'], JSON.stringify(connected));
  });
}

test('phone Host device groups have no figures and space both headings alike', {skip, timeout: 120000}, async t => {
  const page = await openTools(t, 'phone', {width: 390, height: 844});
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const result = await page.evaluate(() => ({
      figures: document.querySelectorAll('.output-route-figure').length,
      groups: ['purek-settings', 'ear-monitor-host-settings'].map(id => {
        const section = document.getElementById(id), box = section.getBoundingClientRect();
        const heading = section.querySelector('.settings-section-heading').getBoundingClientRect();
        const title = section.querySelector('h3').getBoundingClientRect();
        const card = section.querySelector('.settings-section-card');
        const first = [...card.children].find(node => node.getClientRects().length);
        // The content edge of the first visible row (its 44px controls).
        const control = first.getBoundingClientRect().top + parseFloat(getComputedStyle(first).paddingTop);
        return {titleTop: title.top - box.top, headingToControl: control - heading.bottom, padding: getComputedStyle(first).paddingTop};
      }),
    }));
    const detail = theme + ' ' + JSON.stringify(result);
    assert.equal(result.figures, 0, detail);
    const [cast, ear] = result.groups;
    assert.ok(Math.abs(cast.titleTop - ear.titleTop) <= 1, detail);
    assert.ok(Math.abs(cast.headingToControl - ear.headingToControl) <= 1, detail);
    assert.equal(ear.padding, '0px', detail);
  }
});
