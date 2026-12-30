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
import {useShippedFont} from './browser/native_page.mjs';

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
      if (!raw.startsWith('{')) return;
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
    return {icon: box(heading.querySelector('.presentation-output-icon')), title: box(document.getElementById(title).closest('.presentation-panel-label-row')),
      toggle: box(heading.querySelector(toggle)), role: role(document.getElementById(title)),
      text: box([...heading.querySelectorAll('.cache-panel-hint')].at(-1))};
  };
  const external = document.querySelector('[data-i18n="display.outputPanelTitle"]'); external.id = 'external-title';
  const usable = selector => { const n = document.querySelector(selector), track = n.matches('input') ? n.nextElementSibling : n; return [n.disabled, getComputedStyle(track).opacity]; };
  return {switches: [usable('#cast-settings .media-output-toggle'), usable('#presentation-output-button')], cast: part('cast-title', '.cache-preview-switch'), external: part('external-title', '#presentation-output-button'),
    height: panel.getBoundingClientRect().height, choices: panel.querySelectorAll('#cast-settings select').length,
    state: (() => {
      const [name, line] = [document.getElementById('cast-output-name'), [...document.querySelectorAll('.cast-output > [role=status]')].find(n => n.getClientRects().length)];
      const look = n => { const s = getComputedStyle(n); return [s.fontSize, s.lineHeight].join('/'); }, other = document.getElementById('presentation-output-status');
      const paint = document.createElement('i'); panel.append(paint);
      const colour = value => { paint.style.color = value; return getComputedStyle(paint).color; };
      const known = {[colour('var(--green)')]: 'on', [colour('var(--danger-text)')]: 'error', [colour('var(--muted)')]: 'quiet'}; paint.remove();
      const base = n => { const r = document.createRange(); r.selectNodeContents(n); return r.getBoundingClientRect().bottom; };
      return {looks: [name, line, other].filter(n => n?.getClientRects().length).map(look), tone: known[getComputedStyle(line).color],
        level: name.getClientRects().length ? Math.abs(base(name) - base(line)) : 0,
        // On two lines only where four characters of the name and the state do not fit beside each other.
        room: !name.getClientRects().length ? 0 : name.parentElement.clientWidth - 56 - 8 - line.getBoundingClientRect().width,
        // Room is only taken from a name that does not fit whole.
        cut: name.scrollWidth > name.clientWidth + 1 && name.getBoundingClientRect().right + 9 < line.getBoundingClientRect().left};
    })(),
    device: box(document.getElementById('cast-open')),
    inside: edge.left >= 0 && edge.right <= innerWidth + 1, sideways: panel.scrollWidth - panel.clientWidth,
    titles: [...panel.querySelectorAll('.cache-panel-label')].filter(n => n.getClientRects().length && n.scrollWidth > n.clientWidth + 1).length};
});

for (const [kind, size] of [['desktop', {width: 1280, height: 800}], ['desktop', {width: 700, height: 700}], ['phone', {width: 390, height: 844}], ['phone', {width: 360, height: 740}]]) {
  test(`${kind} ${size.width}px casting menu gives both outputs one layout`, {skip, timeout: 180000}, async t => {
    const page = await open(t, kind, size);
    await openCastMenu(page);
    const gaps = new Set();
    for (const connected of [false, true]) for (const theme of THEMES) for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(([theme, language, connected]) => {
        applyTheme(theme); setLanguage(language);
        const target = connected ? 'cast' : 'local', data = state.data;
        fetchState = async () => {}; state.eventSource?.close();
        state.data = {...data, cast: {...data.cast, phase: connected ? 'active' : 'idle', connected, busy: false},
          cast_connection: {...data.cast_connection, connected, connection_type: 'dlna', room_name: connected ? 'Living room TV' : null, busy: false},
          media_output: {...data.media_output, available: true, can_manage: true, authorized: connected, busy: false, target, requested_target: target, status: connected ? 'streaming' : 'local'}};
        BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
      }, [theme, language, connected]);
      const m = await menu(page), detail = `${size.width} ${theme} ${language} ${JSON.stringify(m)}`;
      assert.ok(m.inside && m.sideways <= 1, detail);
      assert.equal(m.titles, 0, detail);
      if (language !== 'en') assert.ok(m.cast.title.height <= 25, `the title keeps one line: ${detail}`);
      assert.deepEqual(m.cast.role, m.external.role, detail);
      for (const [a, b] of [[m.cast.icon.left, m.external.icon.left], [m.cast.title.left, m.external.title.left], [m.cast.toggle.right, m.external.toggle.right], [m.cast.icon.left, m.cast.toggle.right]])
        assert.ok(Math.abs(a - b) <= 1, detail);
      // One distance between title and text, also under a title of two lines.
      for (const part of [m.cast, m.external]) gaps.add(Math.round((part.text.top - part.title.top - part.title.height) * 2) / 2);
      for (const part of [m.cast, m.external]) assert.ok(Math.abs(part.icon.top + part.icon.height / 2 - part.toggle.top - part.toggle.height / 2) <= 1, detail);
      // Both switches are always there, dimmed alike without anything to switch on. The one
      // action stands before the switch, on one line with it and clear of the text.
      // What is rarely changed is in the device dialog.
      assert.deepEqual(m.switches, [connected ? [false, '1'] : [true, '0.52'], [true, '0.52']], detail);
      assert.equal(m.choices, 0, detail);
      // The name of the device and both state lines are one size on one line, and the state has its colour.
      assert.equal(new Set(m.state.looks).size, 1, detail);
      assert.ok((m.state.room >= 0 ? m.state.level <= 1 : m.state.level === 20) && !m.state.cut, detail);
      assert.equal(m.state.tone, connected ? 'on' : 'quiet', detail);
      assert.ok(m.device.height >= 29.5, detail);
      const middle = part => part.top + part.height / 2;
      assert.ok(Math.abs(middle(m.device) - middle(m.cast.toggle)) <= 1, detail);
      const gap = m.cast.toggle.left - m.device.left - m.device.width;
      assert.ok(gap >= 8 && gap <= 16, detail);
      assert.ok(m.device.left >= m.cast.text.left + m.cast.text.width, `the state never runs under the button: ${detail}`);
      if (!connected) continue;
      // Off, the button stays where it was and the menu as high.
      const off = await page.evaluate(() => {
        state.data = {...state.data, media_output: {...state.data.media_output, target: 'local', requested_target: 'local', status: 'authorized'}};
        BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
      }).then(() => menu(page));
      assert.deepEqual([off.device.left, off.device.top, off.height, off.state.tone], [m.device.left, m.device.top, m.height, 'on'], JSON.stringify(off));
      const failed = await page.evaluate(() => {
        state.data = {...state.data, media_output: {...state.data.media_output, target: 'cast', requested_target: 'cast', status: 'error', last_error: 'cast_output_interrupted'}};
        BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
      }).then(() => menu(page));
      assert.equal(failed.state.tone, 'error', JSON.stringify(failed));
      // Whatever went wrong reads in lines as wide as the column, not beside a cut name.
      assert.ok(failed.cast.text.width >= m.cast.text.width - 1 && failed.cast.text.height <= 60, JSON.stringify(failed));
      await page.evaluate(() => { state.data = {...state.data, media_output: {...state.data.media_output, last_error: null}}; });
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
      ['casting', {connected: true}, {target: 'cast', requested_target: 'cast', status: 'streaming'}, null, 'output-waves', true, false],
      ['connecting', {connected: true, phase: 'recovering'}, {target: 'cast', requested_target: 'cast', status: 'streaming'}, null, 'output-waves', false, true],
      ['error', {connected: true}, {target: 'cast', requested_target: 'cast', status: 'error'}, null, 'output-alert', false, false],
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
          const words = document.createRange(); words.selectNodeContents(label);
          const lines = [...words.getClientRects()], last = Math.max(...lines.map(line => line.top)), text = {right: Math.max(...lines.filter(line => line.top > last - 9).map(line => line.right))}, end = row.querySelector('.cache-preview-switch, .media-output-pipeline-test').getBoundingClientRect(), help = row.querySelector('.cache-advanced-info-button')?.getBoundingClientRect();
          const s = getComputedStyle(label), r = row.getBoundingClientRect(), own = getComputedStyle(row);
          return {id: row.id, left: words.getBoundingClientRect().left - left, right: right - end.right, height: r.height, line: own.borderTopWidth,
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

test('an open menu of the top bar follows its button when a label or a neighbor changes the bar', {skip, timeout: 60000}, async t => {
  const page = await open(t, 'desktop', {width: 1280, height: 800});
  // No pointer over the bar and no new snapshot: either would put the menu right by itself.
  await page.evaluate(() => { applyStateSnapshot = () => false; });
  await page.mouse.move(5, 700);
  for (const [name, show] of [['phone access', 'setRemoteQrPinned(true)'], ['Cast devices', 'elements.presentationSettingsToggle.click()']]) {
    await page.evaluate(show);
    const ends = () => page.evaluate(async name => {
      for (let n = 0; n < 4; n += 1) await new Promise(requestAnimationFrame);
      const [button, menu] = name === 'phone access' ? [elements.remoteMiniTrigger, elements.remoteMiniPopover] : [elements.presentationSettingsToggle, elements.presentationSettingsPanel];
      return [button, menu].map(node => Math.round(node.getBoundingClientRect().right));
    }, name);
    const seen = new Set();
    for (const change of ["setLanguage('ja')", "setLanguage('zh')", "setLanguage('en')", "document.getElementById('network-status').hidden = false", "document.getElementById('network-status').hidden = true"]) {
      await page.evaluate(change);
      const [button, end] = await ends();
      assert.ok(Math.abs(button - end) <= 1, `${name} after ${change}: the menu ends at ${end}, its button at ${button}`);
      seen.add(button);
    }
    assert.ok(seen.size > 2, `the button of ${name} moved: ${[...seen]}`);
  }
});

test('the narrowest phone keeps both titles of the casting menu on one line beside their help', {skip, timeout: 90000}, async t => {
  const page = await open(t, 'phone', {width: 320, height: 640});
  await useShippedFont(page);
  await openCastMenu(page);
  for (const connected of [false, true]) for (const language of ['zh', 'en', 'ja']) {
    const seen = await page.evaluate(([language, connected]) => {
      setLanguage(language);
      const target = connected ? 'cast' : 'local', data = state.data;
      state.data = {...data, cast: {...data.cast, phase: connected ? 'active' : 'idle', connected, busy: false},
        cast_connection: {...data.cast_connection, connected, connection_type: 'dlna', room_name: connected ? 'Living room TV' : null, busy: false},
        media_output: {...data.media_output, available: true, can_manage: true, authorized: connected, busy: false, target, requested_target: target, status: connected ? 'streaming' : 'local'}};
      BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
      const panel = document.getElementById('presentation-settings-panel');
      return [...panel.querySelectorAll('.presentation-panel-heading')].filter(node => node.getClientRects().length).map(heading => {
        const label = heading.querySelector('.cache-panel-label'), range = document.createRange(); range.selectNodeContents(label);
        const lines = new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size, text = range.getBoundingClientRect();
        const glyph = heading.querySelector('.cache-advanced-info-button svg, .cache-advanced-info-button')?.getBoundingClientRect();
        return {lines, help: Math.round((glyph.left + glyph.width / 2 - text.right) * 10) / 10, sideways: panel.scrollWidth - panel.clientWidth};
      });
    }, [language, connected]);
    assert.equal(seen.length, 2, language);
    for (const title of seen) assert.ok(title.lines === 1 && title.help > 0 && title.help <= 28 && title.sideways <= 1, `${language} ${connected} ${JSON.stringify(seen)}`);
  }
});

test('casting texts never leave one character on their last line', {skip, timeout: 60000}, async t => {
  const page = await open(t, 'phone', {width: 393, height: 740});
  await page.evaluate(() => { BilikaraCast.show('devices'); });
  await page.locator('#cast-modal').waitFor({state: 'visible'});
  const lone = await page.evaluate(() => {
    const found = [], dialog = document.createElement('dialog');
    dialog.className = 'cast-self-test'; document.body.append(dialog); dialog.showModal();
    const samples = [['zh', 'cast.test.handoffHint', 'p'], ['ja', 'cast.test.handoffHint', 'p'], ['zh', 'cast.test.numbers', 'legend'], ['ja', 'cast.foundCount', 'title']];
    for (const [language, key, kind] of samples) {
      setLanguage(language);
      const text = t(key, {count: 3}), title = document.getElementById('cast-devices-title');
      const node = kind === 'title' ? title : document.createElement(kind);
      const holder = kind === 'title' ? title.parentElement : document.createElement('div');
      if (kind !== 'title') { holder.append(node); dialog.append(holder); }
      node.textContent = text; node.hidden = false;
      const size = parseFloat(getComputedStyle(node).fontSize), range = document.createRange(), leaf = node.firstChild;
      let wrapped = 0;
      for (let width = size * 7; width < size * (text.length + 1); width += size / 4) {
        node.style.cssText = `flex:none;box-sizing:content-box;width:${width}px`;
        const tops = []; for (let i = 0; i < text.length; i++) { range.setStart(leaf, i); range.setEnd(leaf, i + 1); const rect = range.getClientRects()[0]; if (rect?.width) tops.push(Math.round(rect.top)); }
        const last = tops.filter(top => top === tops.at(-1)).length;
        if (last < tops.length) wrapped++;
        if (last === 1) found.push([language, key, width]);
      }
      if (!wrapped) found.push([language, key, 'never wrapped']);
      node.style.cssText = ''; if (kind !== 'title') holder.remove();
    }
    dialog.remove(); return found;
  });
  assert.deepEqual(lone, []);
});

// The Remote's menu: every row has its picture, title and place alike, and only
// phone access (its connection) and casting show a state.
for (const [width, language, theme] of [[320, 'en', 'dark'], [360, 'ja', 'blue'], [390, 'zh', 'light']])
  test(`Remote menu rows are alike at ${width}px in ${language}`, {skip, timeout: 60000}, async t => {
    const host = await open(t, 'phone', {width, height: 740});
    const page = await host.context().newPage(), errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(new URL('/remote', host.url()).href);
    await page.locator('#remote-identity-input').fill('Rows');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => state.data && t('ktv.state.none') !== 'ktv.state.none'
      && !document.querySelector('#remote-identity-modal:not(.hidden), dialog[open]'));
    await page.evaluate(([language, theme]) => { setLanguage(language); applyTheme(theme); }, [language, theme]);
    await page.waitForFunction(() => document.querySelector('#remote-qr-toggle .remote-menu-row-state').textContent === t('remote.connectionConnected'));
    await page.locator('#remote-menu-toggle').click();
    await page.evaluate(() => { window.menuRows = () => {
      const panel = document.getElementById('remote-menu-panel'), left = node => node.getBoundingClientRect().left;
      const list = [...panel.querySelectorAll('.remote-menu-section-toggle')];
      const picture = row => row.querySelector('.remote-menu-row-icon').getBoundingClientRect();
      const title = row => row.querySelector('.remote-menu-section-title');
      return {ids: list.map(row => row.id), pictures: list.map(row => [picture(row).left - left(panel), picture(row).width]),
        titles: list.map(row => left(title(row)) - left(panel)), fonts: list.map(row => { const s = getComputedStyle(title(row)); return [s.fontSize, s.fontWeight, s.color]; }),
        dividers: [...panel.querySelectorAll('.remote-menu-divider')].map(node => left(node) - left(panel)),
        heights: list.map(row => row.getBoundingClientRect().height),
        colors: list.map(row => { const node = row.querySelector('.remote-menu-row-state'); return node && getComputedStyle(node).color; }),
        states: list.map(row => [...row.querySelectorAll('.remote-menu-row-state')].map(node => node.getClientRects().length > 0 && node.textContent)),
        overlap: list.some(row => { const end = title(row).getBoundingClientRect().right, next = [...row.querySelectorAll('.remote-menu-row-state')].filter(node => node.getClientRects().length); return next.some(node => left(node) < end); }),
        overflow: panel.scrollWidth - panel.clientWidth};
    }; });
    const seen = await page.evaluate(() => { render(); return menuRows(); }), first = values => values.every(value => JSON.stringify(value) === JSON.stringify(values[0]));
    assert.deepEqual(seen.ids, ['remote-qr-toggle', 'ktv-menu-toggle', 'remote-settings-toggle']);
    for (const values of [seen.pictures, seen.titles, seen.fonts, seen.dividers]) assert.ok(first(values), JSON.stringify(seen));
    assert.ok(Math.abs(seen.dividers[0] - seen.titles[0]) < 0.1, 'the dividers start under the titles');
    assert.deepEqual(seen.fonts[0].slice(0, 2), ['16px', '700']);
    assert.ok(seen.heights.every(height => height >= 44), JSON.stringify(seen.heights));
    const words = await page.evaluate(() => [t('remote.connectionConnected'), t('ktv.state.none')]);
    assert.deepEqual(seen.states, [[words[0]], [words[1]], []], 'only phone access and casting have a state');
    assert.equal(seen.overlap, false); assert.equal(seen.overflow, 0);
    const tones = await page.evaluate(() => {
      const probe = document.createElement('i'); document.body.append(probe);
      const tone = value => { probe.style.color = value; return getComputedStyle(probe).color; };
      const result = [tone('var(--muted)'), tone('var(--danger-btn-color)')]; probe.remove();
      BilikaraKtvRemote.room({status: 'error', connected: false}, null);
      return [...result, menuRows().colors[1]];
    });
    assert.deepEqual(seen.colors, [tones[0], tones[0], null], 'the usual states are quiet');
    assert.equal(tones[2], tones[1], 'failed casting is in the danger color');
    // Casting accents its picture; a lost connection has its action below, under the title.
    // Measured at once: the next snapshot of the real Host has no receiver.
    const casting = await page.evaluate(() => {
      BilikaraKtvRemote.room({status: 'connected', connected: true, connection_type: 'dlna'}, {target: 'cast'});
      state.remoteConnectionPhase = 'offline'; renderRemoteConnectionStatus();
      const action = document.getElementById('remote-menu-reconnect').getBoundingClientRect(), row = document.getElementById('remote-qr-toggle');
      return {...menuRows(), active: document.getElementById('ktv-menu-toggle').classList.contains('is-active'), word: t('cast.phase.active'), offline: t('remote.connectionOffline'),
        action: [action.left - row.querySelector('.remote-menu-section-title').getBoundingClientRect().left, action.top >= row.getBoundingClientRect().bottom, action.height >= 30]};
    });
    assert.deepEqual(casting.states[1], [casting.word]);
    assert.equal(casting.active, true);
    assert.deepEqual(casting.states[0], [casting.offline]);
    assert.deepEqual(casting.colors, [tones[1], tones[0], null], 'offline is in the danger color, casting is not');
    assert.deepEqual([Math.abs(casting.action[0]) < 0.1, ...casting.action.slice(1)], [true, true, true], JSON.stringify(casting.action));
    assert.equal(casting.overlap, false, JSON.stringify(casting)); assert.equal(casting.overflow, 0);
    assert.deepEqual(errors, []);
  });

test('the state of a cast is green only while it plays', {skip, timeout: 60000}, async t => {
  const page = await open(t, 'desktop', {width: 1280, height: 800});
  await openCastMenu(page);
  const tones = await page.evaluate(() => {
    fetchState = async () => {}; state.eventSource?.close();
    const colour = value => { const node = document.body.appendChild(document.createElement('i')); node.style.color = value; const c = getComputedStyle(node).color; node.remove(); return c; };
    const names = {[colour('var(--green)')]: 'green', [colour('var(--danger-text)')]: 'red', [colour('var(--muted)')]: 'gray'};
    return Object.fromEntries(['starting', 'streaming', 'pausing', 'paused', 'waiting', 'stopping', 'error'].map(status => {
      state.data = {...state.data, cast: {...state.data.cast, phase: 'active', connected: true, busy: false}, cast_connection: {...state.data.cast_connection, connected: true, room_name: 'TV', connection_type: 'dlna', busy: false},
        media_output: {...state.data.media_output, available: true, can_manage: true, authorized: true, busy: false, target: 'cast', requested_target: 'cast', status, last_error: status === 'error' ? 'cast_network' : null}};
      BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
      return [status, names[getComputedStyle(document.querySelector('#cast-settings .media-output-status')).color]];
    }));
  });
  assert.deepEqual(tones, {starting: 'gray', streaming: 'green', pausing: 'gray', paused: 'gray', waiting: 'gray', stopping: 'gray', error: 'red'});
});

test('without a device the menu has one action, which opens where a device was looked for last time', {skip, timeout: 90000}, async t => {
  const page = await open(t, 'desktop', {width: 1280, height: 800}), searches = [];
  await page.route('**/api/cast/discover', route => { searches.push(1); return route.continue(); });
  const selected = () => page.evaluate(() => document.querySelector('.cast-views [aria-selected="true"]').dataset.castView);
  const visit = async () => {
    await openCastMenu(page);
    assert.equal(await page.locator('#cast-settings :is(button, input):not(.cache-advanced-info-button):enabled:visible').count(), 1);
    await page.locator('#cast-open').click();
    await page.locator('#cast-modal').waitFor({state: 'visible'});
  };
  const leave = async () => { await page.locator('#cast-close').click(); await page.locator('#cast-modal').waitFor({state: 'hidden'}); };
  const answered = page.waitForResponse('**/api/cast/discover');
  await visit();
  assert.equal(await selected(), 'devices');
  await answered;
  assert.equal(searches.length, 1, 'the list looks for devices at once');
  await page.locator('#cast-view-scan').click();
  assert.equal(await selected(), 'scan');
  await leave(); await visit();
  assert.equal(await selected(), 'scan', 'the scanner is remembered');
  assert.equal(searches.length, 1);
  await page.locator('#cast-view-devices').click();
  await leave(); await visit();
  assert.equal(await selected(), 'devices');
});

for (const [kind, size] of [['desktop', {width: 900, height: 640}], ['phone', {width: 393, height: 640}]])
  test(`a long device list stops above the dialog's actions (${kind})`, {skip, timeout: 90000}, async t => {
    const page = await open(t, kind, size);
    await page.evaluate(() => { BilikaraCast.show('devices'); });
    await page.locator('#cast-modal').waitFor({state: 'visible'});
    const seen = await page.evaluate(() => {
      const renderers = ['one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight'].map(key => ({device_key: key, label: `TV ${key}`}));
      const list = connected => {
        const data = structuredClone(state.data);
        // A listed TV is disconnected from its own row; a room outside the list needs the actions below.
        data.cast = {...data.cast, phase: connected ? 'active' : 'idle', busy: false, connected, selected: null, renderers, discovery_outcome: 'found'};
        data.cast_connection = {...data.cast_connection, connected, connection_type: 'purek', room_name: connected ? 'Room 8' : null, busy: false};
        for (const part of [data, data.cast_connection, data.media_output]) for (const key of ['revision', 'state_revision']) if (part && key in part) part[key] += 1000;
        state.data = data; render();
        const body = document.getElementById('cast-body'), actions = document.querySelector('.cast-modal-actions'), card = body.closest('.selection-modal-card');
        const last = [...body.querySelectorAll('.cast-device')].at(-1).getBoundingClientRect(), box = body.getBoundingClientRect();
        body.scrollTop = body.scrollHeight;
        return {devices: body.querySelectorAll('.cast-device').length, scrolls: body.scrollHeight > body.clientHeight + 1, actions: actions.checkVisibility(),
          gap: actions.getBoundingClientRect().top - box.bottom, inset: card.getBoundingClientRect().bottom - box.bottom, last: last.height};
      };
      return [list(true), list(false)];
    });
    for (const view of seen) assert.deepEqual([view.devices, view.scrolls], [8, true], JSON.stringify(seen));
    assert.deepEqual(seen.map(view => view.actions), [true, false]);
    assert.equal(Math.round(seen[0].gap), 12, 'the list ends above the actions');
    assert.ok(seen[1].inset <= 12, `without actions the list reaches into the inset: ${JSON.stringify(seen[1])}`);
  });

test('the audio track can be chosen while this computer tests its own output', {skip, timeout: 60000}, async t => {
  const page = await open(t, 'desktop', {width: 1280, height: 800});
  const sent = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {}; render = () => {};
    const sent = [];
    apiPostExactStateCommand = async (url, body) => { sent.push([url, body.variant_id]); return {commandApplied: true}; };
    state.data.current_item = {id: 'song', selected_audio_variant_id: 'one',
      audio_variants: [{id: 'one', label: '原唱', audio_url: '/a'}, {id: 'two', label: '伴奏', audio_url: '/b'}]};
    // The second song of the test never mounts an ordinary local player.
    state.data.media_output = {...state.data.media_output, target: 'native', pipeline_level: 'L1'};
    state.hostPlaybackSession = null; state.audioVariantSwitchUnlockAt = 0;
    await selectHostAudioVariant('two');
    return sent;
  });
  assert.deepEqual(sent, [['/api/player/audio-variant', 'two']]);
});

test('screens cannot be numbered while a cast holds their windows', {skip, timeout: 60000}, async t => {
  const page = await open(t, 'desktop', {width: 1280, height: 800});
  const seen = await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    tauriInvoke = () => async () => null;
    const display = (id, index) => ({id, index, name: id, width: 1920, height: 1080, scaleFactor: 1, controller: index === 0, primary: index === 0, selectable: index > 0, identifiable: true});
    state.presentationDisplayInfo = {displays: [display('laptop', 0), display('tv', 1)]};
    const disabled = (mode, phase) => { state.presentationSession = {...state.presentationSession, mode, phase}; renderPresentationOutputControl(); return elements.presentationIdentifyButton.disabled; };
    return [disabled('singleScreen', 'inactive'), disabled('networkRenderer', 'active'), disabled('networkRenderer', 'inactive')];
  });
  assert.deepEqual(seen, [false, true, false]);
});
