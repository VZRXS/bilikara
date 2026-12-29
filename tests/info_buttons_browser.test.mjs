// Help buttons stand in one place and answer in one area on every client
// (AGENTS.md §5.3): 13px behind the end of the text they explain, level with
// that line, 32px targets for a mouse and 44px for touch, free of other controls.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import * as native from './browser/native_page.mjs';

before(native.prepareHost, {timeout: 300000});
const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
const parts = '{preferred_page: 1, pages: [{page: 1, part: "A", duration: 30}, {page: 2, part: "B", duration: 40}]}';
const press = selector => `document.querySelector('${selector}').click()`;
const casting = `(() => {
  fetchState = async () => {}; state.eventSource?.close();
  state.data = {...state.data, cast: {...state.data.cast, phase: 'active', connected: true, busy: false}, cast_connection: {...state.data.cast_connection, connected: true, room_name: 'TV', connection_type: 'dlna', busy: false},
    media_output: {...state.data.media_output, available: true, can_manage: true, authorized: true, busy: false, target: 'cast', requested_target: 'cast', status: 'streaming'}};
  BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();
  document.querySelector('#presentation-settings-toggle').click();
})()`;
const HOST = {playback: '0', cast: casting, access: 'setRemoteQrPinned(true)', parts: `openBindingModal({}, ${parts})`, devices: `BilikaraCast.show('devices')`,
  settings: `document.querySelector('#work-rail-settings')?.getClientRects().length ? document.querySelector('#work-rail-settings').click() : (document.querySelector('[data-android-page="my"]').click(), document.querySelector('#android-open-settings').click())`};
const REMOTE = {sheet: press('#playback-dock'), parts: `openBindingSheet({}, ${parts})`, export: `document.getElementById('history-export-dialog').showModal()`,
  menu: `document.querySelector('#remote-menu-toggle').click(); document.querySelector('#ktv-menu-toggle').click()`, cast: `document.getElementById('ktv-remote-modal').showModal()`};

// Every help button that is on screen and not covered, against the text before it.
const measure = () => [...document.querySelectorAll('.cache-advanced-info-button, .remote-info-button')].flatMap(button => {
  const glyph = button.querySelector('.contextual-info-glyph');
  if (!glyph?.getClientRects().length || getComputedStyle(button).visibility === 'hidden') return [];
  button.scrollIntoView({block: 'center'});
  const box = button.getBoundingClientRect(), icon = glyph.getBoundingClientRect(), y = box.top + box.height / 2;
  const own = (x, y) => button.contains(document.elementFromPoint(x, y));
  if (!own(icon.left + 9, icon.top + 9)) return [];
  const corners = [[box.left + 4, y], [box.right - 4, y], [box.left + box.width / 2, box.top + 4], [box.left + box.width / 2, box.bottom - 4]];
  // Half behind an open menu or dialog is not on screen either.
  const panel = node => node?.closest('dialog, [role="dialog"], .selection-modal, #remote-mini-popover');
  if (corners.some(([x, y]) => panel(document.elementFromPoint(x, y)) !== panel(button))) return [];
  // Another control under this target would lose a part of its own.
  const lost = [...document.querySelectorAll('button, a[href], select, input:not([type="hidden"]), .cache-preview-switch')].filter(node => {
    if (node === button || panel(node) !== panel(button) || !node.getClientRects().length || getComputedStyle(node).visibility === 'hidden') return false;
    const other = node.getBoundingClientRect(), seen = document.elementFromPoint(other.left + other.width / 2, other.top + other.height / 2);
    return node.contains(seen) && Math.min(box.right, other.right) - Math.max(box.left, other.left) > .6 && Math.min(box.bottom, other.bottom) - Math.max(box.top, other.top) > .6;
  }).map(node => node.id || node.className);
  let text = null;
  for (let row = button.parentElement; row && !text; row = row.parentElement) {
    const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (!node.textContent.trim() || button.contains(node) || node.parentElement.closest('[role="tooltip"], .sr-only')) continue;
      const range = document.createRange(); range.selectNodeContents(node);
      for (const line of range.getClientRects()) if (line.width && line.right <= icon.left + 1 && line.top < icon.bottom && line.bottom > icon.top && (!text || line.right > text.right))
        text = {right: line.right, middle: line.top + line.height / 2, words: node.textContent.trim().slice(0, 14)};
    }
  }
  return [{help: button.getAttribute('aria-describedby') || button.id, text: text?.words, gap: text && Math.round((icon.left - text.right) * 10) / 10,
    level: text && Math.round((icon.top + icon.height / 2 - text.middle) * 10) / 10, size: [box.width, box.height], lost,
    look: (own => [own.width, own.height, own.borderTopWidth, own.borderRadius, own.fontSize, getComputedStyle(glyph, '::before').borderTopWidth, getComputedStyle(glyph, '::after').height].join(' '))(getComputedStyle(glyph)),
    free: corners.every(([x, y]) => own(x, y))}];
});

test('help buttons keep one distance, level and target on every client', {skip, timeout: 120000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Help '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  const seen = {desktop: 0, android: 0, remote: 0}, odd = [], looks = new Set();
  await Promise.all([['/', 'desktop', HOST, {width: 1280, height: 800}], ['/', 'android', HOST, {width: 390, height: 844}], ['/remote', 'remote', REMOTE, {width: 390, height: 844}],
    ['/', 'android', HOST, {width: 320, height: 844}], ['/remote', 'remote', REMOTE, {width: 320, height: 844}]]
    .flatMap(([url, platform, places, viewport]) => Object.entries(places).map(async ([place, code]) => {
      const touch = platform !== 'desktop', context = await browser.newContext({viewport, hasTouch: touch, isMobile: touch, reducedMotion: 'reduce'});
      await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
      if (platform !== 'remote') await context.route(target => target.pathname === '/', async route => {
        const response = await route.fetch();
        await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
      });
      const page = await context.newPage();
      await page.goto(host.base + url);
      await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
      const name = page.locator('#remote-identity-input');
      if (platform === 'remote' && await name.isVisible()) {
        await name.fill(`Phone ${place} ${viewport.width}`); await page.keyboard.press('Enter');
        await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
      }
      await page.evaluate(([code, language]) => { setLanguage(language); (0, eval)(code); document.activeElement?.blur(); document.getElementById('account-share-setting')?.removeAttribute('hidden'); }, [code, viewport.width < 340 ? 'en' : 'zh']);
      await page.waitForFunction(() => document.getAnimations().every(animation => animation.playState !== 'running' || animation.effect.getTiming().iterations === Infinity));
      const buttons = await page.evaluate(measure), target = touch ? 44 : 32;
      seen[platform] += buttons.length; buttons.forEach(button => looks.add(button.look));
      odd.push(...buttons.filter(button => !(button.free && !button.lost.length && button.size.every(side => Math.abs(side - target) < .1) && button.gap >= 12 && button.gap <= 14 && Math.abs(button.level) <= 1.5)).map(button => ({where: `${platform} ${viewport.width} ${place}`, ...button})));
      await context.close();
    })));
  assert.deepEqual(odd, []);
  assert.equal(looks.size, 1, `one drawing of the i on every client: ${[...looks]}`);
  assert.ok(Object.values(seen).every(count => count >= 7), JSON.stringify(seen));
});

// Every width that a phone or a window leaves to a setting, in both engines: the button never stands alone
// on a line, nor in the middle beside two of them, nor behind an empty rest.
test('a help button follows the end of its text, also where that takes two lines', {skip, timeout: 60000}, async () => {
  const css = readFileSync(path.join(root, 'static/ui-surfaces.css'), 'utf8');
  for (const engine of [chromium, webkit]) {
    const browser = await engine.launch({headless: true});
    try {
      const page = await browser.newPage({viewport: {width: 500, height: 400}});
      await page.setContent(`<style>${css}</style><style>.cache-advanced-info-button{width:44px;height:44px;border:0;padding:0;display:inline-grid;align-items:center}body{font:700 12px/16px sans-serif}</style>
        <div id="room" class="remote-access-meta" style="position:relative"><div class="help-label settings-switch-name"><span id="text"></span>
        <span class="cache-advanced-info"><button class="cache-advanced-info-button"><span class="contextual-info-glyph">i</span></button></span></div></div>`);
      const {seen, odd, wrapped} = await page.evaluate(() => {
        const room = document.getElementById('room'), text = document.getElementById('text'), glyph = document.querySelector('.contextual-info-glyph'), range = document.createRange(), odd = [];
        let seen = 0, wrapped = 0;
        for (const words of ['Automatically switch between access points', 'Casting', 'Dim the screen while casting', '无线投屏', 'キャスト中はダウンロードを控える']) for (let width = 95; width <= 420; width++) {
          room.style.width = width + 'px'; text.textContent = words; range.selectNodeContents(text);
          const lines = [...range.getClientRects()].filter(line => line.width > 2), last = lines.at(-1), icon = glyph.getBoundingClientRect();
          const gap = icon.left - last.right, level = icon.top + icon.height / 2 - last.top - last.height / 2;
          seen++; if (lines.length > 1) wrapped++;
          if (Math.abs(gap - 13) > 1 || Math.abs(level) > 1.6) odd.push([words, width, gap, level]);
        }
        return {seen, odd, wrapped};
      });
      assert.deepEqual(odd, [], engine.name());
      assert.ok(seen > 1500 && wrapped > 200, `${engine.name()}: ${wrapped} of ${seen} take several lines`);
    } finally { await browser.close(); }
  }
});

// `text-wrap: pretty` of WebKit evens out a whole paragraph: most Chinese lines ended early there.
test('the lines of every help bubble are full on an iPhone, and none holds a single character', {skip: native.skip, timeout: 60000}, async t => {
  const {page} = await native.open(t, webkit, 'ios');
  for (const language of ['zh', 'ja']) {
    const {lines, early, lone} = await page.evaluate(language => {
      setLanguage(language);
      const found = {lines: 0, early: [], lone: []}, range = document.createRange();
      for (const source of document.querySelectorAll('.cache-advanced-tooltip[role="tooltip"]')) {
        const bubble = document.body.appendChild(source.cloneNode(true));
        bubble.removeAttribute('popover'); bubble.hidden = false;
        bubble.style.cssText = 'position:fixed;inset:0 auto auto 0;display:block;width:320px;max-height:none;box-sizing:border-box;padding:14px;transform:none';
        for (const block of bubble.querySelector('.help-item') ? bubble.querySelectorAll('.help-item') : [bubble]) {
          const edge = block.getBoundingClientRect().right - (block === bubble ? 14 : 0), rows = [], walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
          let ended = false; // The text itself begins a line here: a line break, or another part of the bubble.
          for (let node; (node = walker.nextNode());) for (let i = 0; i < node.length; i++) {
            if (node.data[i] === '\n' || i === 0 && !node.parentElement.matches('.line-end, .help-item')) ended = true;
            range.setStart(node, i); range.setEnd(node, i + 1);
            const box = range.getBoundingClientRect(), last = rows.at(-1);
            if (!box.width) continue;
            if (last && Math.abs(last.top - box.top) < 6) { last.right = box.right; last.text += node.data[i]; }
            else { if (last) last.ended = ended; rows.push({top: box.top, right: box.right, text: node.data[i]}); }
            ended = false;
          }
          found.lines += rows.length;
          // A word in Latin letters or the kept end of the text may leave a little more room than one character.
          const size = parseFloat(getComputedStyle(block).fontSize);
          rows.slice(0, -1).forEach(row => { if (!row.ended && edge - row.right > size * 5) found.early.push(row.text); });
          if (rows.length > 1 && !rows.at(-2).ended && rows.at(-1).text.replace(/[。，、！？）」]/g, '').trim().length < 2) found.lone.push(rows.at(-2).text + '|' + rows.at(-1).text);
        }
        bubble.remove();
      }
      return found;
    }, language);
    assert.ok(lines > 60, `${language}: ${lines} lines measured`);
    assert.deepEqual({early, lone}, {early: [], lone: []}, language);
  }
});
