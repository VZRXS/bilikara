// The casting menu and its settings group on the real Host: both outputs share
// one layout, the button is as large as its neighbor and shows the state by its
// icon, and every setting has its name and help on the left, its switch at the
// right edge.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {openCastMenu, openHostSettingControl} from './browser/host_tool_navigation.mjs';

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

async function open(t, kind, {width, height}) {
  const isAlpha = kind === 'phone';
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Cast menu '));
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
  return page;
}

// Both sections of the menu, measured from the panel's own edges.
const menu = page => page.evaluate(() => {
  const panel = document.getElementById('presentation-settings-panel'), edge = panel.getBoundingClientRect();
  const role = node => { const s = getComputedStyle(node); return [s.fontSize, s.fontWeight, s.lineHeight, s.color]; };
  const box = node => { const r = node.getBoundingClientRect(); return {left: r.left - edge.left, right: edge.right - r.right, top: r.top - edge.top, width: r.width, height: r.height}; };
  const part = (title, toggle) => {
    const heading = document.getElementById(title).closest('.presentation-panel-heading');
    return {icon: box(heading.querySelector('.presentation-output-icon')), title: box(document.getElementById(title)),
      toggle: box(heading.querySelector(toggle)), role: role(document.getElementById(title)),
      text: box([...heading.querySelectorAll('.cache-panel-hint')].at(-1))};
  };
  const external = document.querySelector('[data-i18n="display.outputPanelTitle"]'); external.id = 'external-title';
  return {cast: part('cast-title', '.cache-preview-switch'), external: part('external-title', '#presentation-output-button'),
    tools: [...document.querySelectorAll('.cast-menu-tools button')].filter(n => n.getClientRects().length).map(box),
    inside: edge.left >= 0 && edge.right <= innerWidth + 1, sideways: panel.scrollWidth - panel.clientWidth,
    titles: [...panel.querySelectorAll('.cache-panel-label')].filter(n => n.getClientRects().length && n.scrollWidth > n.clientWidth + 1).length};
});

for (const [kind, size] of [['desktop', {width: 1280, height: 800}], ['desktop', {width: 700, height: 700}], ['phone', {width: 390, height: 844}], ['phone', {width: 360, height: 740}]]) {
  test(`${kind} ${size.width}px casting menu gives both outputs one layout`, {skip, timeout: 180000}, async t => {
    const page = await open(t, kind, size);
    await openCastMenu(page);
    const gaps = new Set();
    for (const theme of THEMES) for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(([theme, language]) => { applyTheme(theme); setLanguage(language); }, [theme, language]);
      const m = await menu(page), detail = `${size.width} ${theme} ${language} ${JSON.stringify(m)}`;
      assert.ok(m.inside && m.sideways <= 1, detail);
      assert.equal(m.titles, 0, detail);
      assert.deepEqual(m.cast.role, m.external.role, detail);
      for (const [a, b] of [[m.cast.icon.left, m.external.icon.left], [m.cast.title.left, m.external.title.left], [m.cast.toggle.right, m.external.toggle.right], [m.cast.icon.left, m.cast.toggle.right]])
        assert.ok(Math.abs(a - b) <= 1, detail);
      // One distance between title and text, also under a title of two lines.
      for (const part of [m.cast, m.external]) gaps.add(Math.round((part.text.top - part.title.top - part.title.height) * 2) / 2);
      for (const part of [m.cast, m.external]) assert.ok(Math.abs(part.icon.top + part.icon.height / 2 - part.toggle.top - part.toggle.height / 2) <= 1, detail);
      // Scan and find start at the inset and stay apart.
      assert.equal(m.tools.length, 2, detail);
      assert.ok(Math.abs(m.tools[0].left - m.cast.icon.left) <= 1, detail);
      assert.ok(m.tools.every(tool => tool.height >= 29.5 && tool.right >= m.cast.toggle.right - 1), detail);
    }
    assert.deepEqual([...gaps], [4], 'title and text keep one distance');
  });

  test(`${kind} ${size.width}px casting button shows the output by its icon`, {skip, timeout: 120000}, async t => {
    const page = await open(t, kind, size);
    const shown = () => page.evaluate(() => {
      const icon = document.getElementById('cast-output-icon'), toggle = document.getElementById('presentation-settings-toggle');
      const seen = [...icon.children].filter(n => getComputedStyle(n).display !== 'none').map(n => n.getAttribute('class'));
      const screen = getComputedStyle(icon.querySelector('.output-screen'));
      const a = toggle.getBoundingClientRect(), b = document.getElementById('remote-mini-trigger').getBoundingClientRect();
      return {state: icon.dataset.outputState, glyph: seen.filter(name => !['output-screen', 'output-stand'].includes(name)).join(),
        filled: screen.fill !== 'none', dashed: screen.strokeDasharray !== 'none', name: toggle.getAttribute('aria-label'),
        text: a.width >= 60, height: Math.abs(a.height - b.height), width: a.width < 60 ? Math.abs(a.width - b.width) : 0};
    });
    // As Rust projects each case; the page only reads it.
    const cases = [
      ['off', {}, {}, null, 'output-waves', false, false],
      ['ready', {connected: true}, {}, null, 'output-waves', false, false],
      ['connecting', {phase: 'connecting'}, {}, null, 'output-waves', false, true],
      ['casting', {connected: true}, {target: 'purek', requested_target: 'purek', status: 'streaming'}, null, 'output-waves', true, false],
      ['connecting', {connected: true, phase: 'recovering'}, {target: 'purek', requested_target: 'purek', status: 'streaming'}, null, 'output-waves', false, true],
      ['error', {connected: true}, {target: 'purek', requested_target: 'purek', status: 'error'}, null, 'output-alert', false, false],
      ['screen', {}, {}, 'active', 'output-play', true, false],
      ['connecting', {}, {}, 'activating', 'output-waves', false, true],
    ];
    const names = new Set();
    for (const [state_, cast, output, phase, glyph, filled, dashed] of cases) {
      await page.evaluate(([cast, output, phase]) => {
        state.data = {...state.data, cast: {phase: 'idle', connected: false, ...cast}, media_output: {target: 'local', requested_target: 'local', status: 'local', ...output}};
        state.presentationSession = {mode: 'localDualScreen', phase: phase || 'inactive', generation: 1};
        renderCastOutputIcon();
      }, [cast, output, phase]);
      const now = await shown(), detail = `${state_} ${JSON.stringify(now)}`;
      assert.deepEqual([now.state, now.glyph, now.filled, now.dashed], [state_, glyph, filled, dashed], detail);
      assert.deepEqual([now.height, now.width], [0, 0], detail);
      assert.equal(now.text, kind === 'desktop' && size.width > 1000, detail);
      names.add(now.name);
    }
    assert.equal(names.size, 6, 'every state has its own name: ' + [...names].join(' | '));
  });

  test(`${kind} ${size.width}px casting settings keep names, help and switches in line`, {skip, timeout: 120000}, async t => {
    const page = await open(t, kind, size);
    await openHostSettingControl(page, 'ear-monitor-host-toggle');
    for (const theme of THEMES) for (const language of ['zh', 'en', 'ja']) {
      const result = await page.evaluate(([theme, language]) => {
        applyTheme(theme); setLanguage(language);
        // The same-SSID switch, dimming and the check are capability gated.
        for (const id of ['cast-wifi-settings', 'cast-dim-settings', 'cast-pipeline-row']) document.getElementById(id).hidden = false;
        const check = document.querySelector('.media-output-pipeline-test');
        check.hidden = false; check.textContent = t('mediaOutput.pipelineTest');
        document.getElementById('cast-wifi-label').textContent = t('cast.autoSwitch.label');
        const card = document.getElementById('cast-preferences-card'), style = getComputedStyle(card), edge = card.getBoundingClientRect();
        const left = edge.left + parseFloat(style.borderLeftWidth) + parseFloat(style.paddingLeft), right = edge.right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
        const rows = [...card.children].filter(n => n.getClientRects().length).map(row => {
          const label = row.querySelector('.settings-switch-name > span:first-child, .ear-monitor-host-label, .cast-pipeline-label');
          const text = label.getBoundingClientRect(), end = row.querySelector('.cache-preview-switch, .media-output-pipeline-test').getBoundingClientRect(), help = row.querySelector('.cache-advanced-info-button')?.getBoundingClientRect();
          const s = getComputedStyle(label), r = row.getBoundingClientRect(), own = getComputedStyle(row);
          return {id: row.id, left: text.left - left, right: right - end.right, height: r.height, line: own.borderTopWidth,
            helpBeside: !help || help.left >= text.right - 1 && help.left - text.right < 12 && help.right <= end.left + 1, role: [s.fontSize, s.fontWeight, s.color]};
        });
        return {rows, overflow: document.documentElement.scrollWidth - innerWidth};
      }, [theme, language]);
      const detail = `${size.width} ${theme} ${language} ${JSON.stringify(result)}`;
      assert.ok(result.rows.length >= 5 && result.overflow <= 1, detail);
      result.rows.forEach((row, index) => {
        assert.ok(Math.abs(row.left) <= 1 && Math.abs(row.right) <= 1 && row.helpBeside && row.height >= 43.5, row.id + ' ' + detail);
        assert.deepEqual(row.role, result.rows[0].role, detail);
        assert.equal(row.line, index ? '1px' : '0px', detail);
      });
    }
  });
}
