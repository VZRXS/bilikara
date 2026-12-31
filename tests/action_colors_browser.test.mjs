// Danger has one meaning (docs/ui/design-decisions.md, "Action roles and
// appearance"): the press loses data or settings, ends a cast connection or
// closes the public room.
// This reads every button of both clients in every state and theme, so a new
// one that names a loss without that color, or wears it without a loss, fails.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {CLIENTS, openClient} from './hidden_states_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY && path.resolve(process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY);
// The whole set. A button whose label starts with "断开" at the moment belongs to it too.
const DANGER = ['#clear-playlist-button', '#clear-history-button', '#cache-clear-button', '#data-reset-button', '#player-reset-button', '#backup-action-button', '#internet-remote-stop',
  '#user-sync-clear', '#cast-wait-disconnect', '#cast-remove', '#developer-tag-reset-confirm', '#developer-tag-reset-delete-mid',
  '#session-user-trash', '[data-action="remove"]', '[data-action="history-remove"]'];
const DISCONNECT = '断开';
const DANGER_CONFIRMATIONS = ['clear-playlist', 'clear-backup', 'clear-history', 'clear-cache', 'reset-data', 'reset-player', 'remove-item', 'remove-history', 'remove-sources', 'user-sync-off'];
const OTHER_CONFIRMATIONS = ['duplicate-add', 'export-history', 'gatcha-uid-add', 'install-app-update', 'prepare-download-source', 'reorder-item', 'restart-application'];
// Labels with such a word that lose nothing of the kind.
const LOSS_WORDS = '清空|清除|清理|删除|移除|断开|重置|拉黑|关闭房间';
const NO_LOSS = [
  '#pool-contributor-clear', // The key can be entered again.
  '#gatcha-pool-config-modal-reset', '#gatcha-pool-config-sheet-reset', // Only the unsaved draft.
  '.search-clear-button', // Only the typed text.
  '.source-retry-cleanup', // Finishes a removal that was confirmed before.
  '#cast-recovery-local', // The way to go on singing after the connection failed.
  '[id^="local-video-remove-"]', // Takes a folder off the list; its files stay where they are.
];
const THEMES = ['light', 'dark', 'blue'];
const LISTS = {DANGER, DISCONNECT, DANGER_CONFIRMATIONS, LOSS_WORDS, NO_LOSS, THEMES};

const readButtons = ({DANGER, DISCONNECT, LOSS_WORDS, NO_LOSS, THEMES}) => {
  const probe = document.createElement('div'); probe.hidden = true;
  for (const template of document.querySelectorAll('template')) probe.append(template.content.cloneNode(true));
  document.body.append(probe);
  const token = (property, name) => { probe.style[property] = `var(${name})`; return getComputedStyle(probe)[property]; };
  const name = node => [node.id || node.dataset.action || node.className, node.textContent.trim()].join(' ');
  const label = node => [node.textContent, node.getAttribute('aria-label'), node.title].join(' ');
  const disconnects = node => node.textContent.trim().startsWith(DISCONNECT) && !NO_LOSS.some(selector => node.matches(selector));
  const named = node => disconnects(node) || DANGER.some(selector => node.matches(selector));
  // The banner's button also goes on with the last session.
  const plain = node => node.id === 'backup-action-button' && !new RegExp(LOSS_WORDS).test(label(node));
  const buttons = [...document.querySelectorAll('button')].filter(node => !plain(node));
  const result = {found: DANGER.filter(selector => document.querySelector(selector)), disconnects: buttons.filter(disconnects).map(node => node.id || node.className), wrong: [],
    unnamed: buttons.filter(node => !named(node) && node.matches('.action-destructive, .danger-button')).map(name),
    undecided: buttons.filter(node => new RegExp(LOSS_WORDS).test(label(node)) && !named(node) && !NO_LOSS.some(selector => node.matches(selector))).map(name)};
  for (const theme of THEMES) {
    applyTheme(theme);
    const danger = token('color', '--danger-btn-color'), primary = token('backgroundColor', '--primary-action-bg');
    for (const node of buttons.filter(named)) {
      const disabled = node.disabled; node.disabled = false;
      const {color, backgroundColor} = getComputedStyle(node);
      node.disabled = disabled;
      if (color !== danger || backgroundColor === primary) result.wrong.push([theme, name(node), color, backgroundColor]);
    }
  }
  probe.remove();
  return result;
};

// Close room keeps the size of the room's actions and takes the paint of the
// shared role in every state, also while it is closing.
const readCloseRoom = ({THEMES}) => {
  const stop = document.getElementById('internet-remote-stop'), shared = document.createElement('button');
  shared.className = 'toolbar-button action-destructive'; stop.after(shared); stop.classList.remove('hidden');
  const numbers = color => (color.match(/[\d.]+/g) || [0, 0, 0, 0]).map(Number);
  const surface = node => {
    const layers = [];
    for (let current = node; current; current = current.parentElement) layers.unshift(numbers(getComputedStyle(current).backgroundColor));
    return layers.reduce((under, [r, g, b, alpha = 1]) => under.map((value, i) => value * (1 - alpha) + [r, g, b][i] * alpha), [255, 255, 255]);
  };
  const luminance = color => color.slice(0, 3).map(value => value / 255).map(value => value <= .04045 ? value / 12.92 : ((value + .055) / 1.055) ** 2.4)
    .reduce((sum, value, i) => sum + value * [.2126, .7152, .0722][i], 0);
  const paint = node => { const {color, backgroundColor, borderTopColor, opacity} = getComputedStyle(node); return [color, backgroundColor, borderTopColor, opacity].join(' '); };
  const {minHeight, borderTopLeftRadius, fontWeight, fontSize} = getComputedStyle(stop);
  const result = {size: [minHeight, borderTopLeftRadius, fontWeight, fontSize, getComputedStyle(stop.parentElement).columnGap], wrong: [], contrast: []};
  for (const theme of THEMES) {
    applyTheme(theme);
    for (const kind of ['ready', 'disabled', 'busy']) {
      for (const node of [stop, shared]) {
        node.disabled = kind !== 'ready';
        if (kind === 'busy') node.setAttribute('aria-busy', 'true'); else node.removeAttribute('aria-busy');
      }
      if (paint(stop) !== paint(shared)) result.wrong.push([theme, kind, paint(stop), paint(shared)]);
      if (kind !== 'ready') continue;
      const [high, low] = [luminance(numbers(getComputedStyle(stop).color)), luminance(surface(stop))].sort((a, b) => b - a);
      result.contrast.push([theme, (high + .05) / (low + .05)]);
    }
  }
  shared.remove();
  return result;
};

// What the Host's own dialogs paint while they are open.
const readDialogs = ({DANGER_CONFIRMATIONS, THEMES}) => {
  const wrong = [], probe = document.body.appendChild(document.createElement('div'));
  const check = (theme, what, destructive, node) => {
    probe.style.color = 'var(--danger-btn-color)'; probe.style.backgroundColor = 'var(--primary-action-bg)';
    const {color: danger, backgroundColor: primary} = getComputedStyle(probe), disabled = node.disabled; node.disabled = false;
    const {color, backgroundColor} = getComputedStyle(node); node.disabled = disabled;
    if (destructive ? color !== danger || backgroundColor === primary : color === danger) wrong.push([theme, what, color, backgroundColor]);
  };
  for (const theme of THEMES) {
    applyTheme(theme);
    for (const type of [...DANGER_CONFIRMATIONS, 'reorder-item']) {
      openConfirm({type, message: type, x: 20, y: 20});
      check(theme, type, type !== 'reorder-item', document.getElementById('confirm-ok'));
      closeConfirm({restoreFocus: false});
    }
    // Lifting a block is the one action of this dialog that loses nothing.
    state.developerMode = true;
    for (const action of ['reset-tags', 'delete-entry', 'reject-entry', 'reject-page', 'blacklist-release', 'blacklist-release-restore']) {
      openDeveloperTagResetModal({bvid: 'BV1fixture', title: 'Fixture', fields: {}, items: []}, action);
      check(theme, action, !action.startsWith('blacklist'), document.getElementById('developer-tag-reset-confirm'));
      closeDeveloperTagResetModal({restoreFocus: false});
    }
    state.developerMode = false;
    // The second tap on the login pill logs out.
    const login = document.getElementById('bbdown-login-button'); login.dataset.logoutArmed = 'true';
    check(theme, 'log out', true, login);
    delete login.dataset.logoutArmed;
  }
  probe.remove();
  return wrong;
};

// The restore banner has neutral hover and press colors of its own.
async function checkBanner(page) {
  await page.addStyleTag({content: '*, *::before, *::after { transition: none !important; animation: none !important; }'});
  await page.evaluate(() => {
    const region = document.createElement('div'), copy = document.getElementById('backup-action-button').cloneNode(true);
    region.className = 'critical-banner-region'; region.style.cssText = 'position:fixed;top:0;left:0;z-index:2147483647;pointer-events:auto';
    copy.id = 'danger-state-probe'; region.append(copy); document.body.append(region);
  });
  const button = page.locator('#danger-state-probe');
  const read = () => button.evaluate(node => {
    const probe = document.createElement('i'); probe.style.cssText = 'color:var(--danger-btn-color);background:var(--danger-btn-hover-bg)';
    document.body.append(probe);
    const colors = target => { const {color, backgroundColor} = getComputedStyle(target); return [color, backgroundColor]; };
    const result = {actual: colors(node), expected: colors(probe)}; probe.remove(); return result;
  });
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await button.hover();
    const hover = await read();
    assert.deepEqual(hover.actual, hover.expected, `${theme}: hover`);
    await page.mouse.down();
    const pressed = await read();
    assert.deepEqual(pressed.actual, pressed.expected, `${theme}: pressed`);
    await page.mouse.up();
  }
}

test('every confirmation of the Host is named as danger or not', () => {
  const source = ['app.js', 'user-sync.js'].map(file => readFileSync(path.join(root, 'static', file), 'utf8')).join('\n');
  const types = new Set([...source.matchAll(/openConfirm\(\{\s*type: ?"([\w-]+)"/g)].map(match => match[1]));
  assert.equal([...source.matchAll(/\bopenConfirm\(\{/g)].length, [...source.matchAll(/openConfirm\(\{\s*type: ?"/g)].length, 'the type comes first');
  assert.deepEqual([...types].sort(), [...DANGER_CONFIRMATIONS, ...OTHER_CONFIRMATIONS].sort());
});

test('a loss is named in one color, and nothing else is', {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 240000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Action colors '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  await Promise.all(CLIENTS.map(async client => {
    const platform = client[1], found = new Set(), disconnects = new Set();
    const {page, enter, states, close} = await openClient(browser, host, client);
    for (const name of states) {
      await enter(name);
      // The trash of the session users is built with their list.
      if (platform !== 'remote') await page.locator('#session-user-trash').waitFor({state: 'attached'});
      await page.addStyleTag({content: '*, *::before, *::after { transition: none !important; animation: none !important; }'});
      const read = await page.evaluate(readButtons, LISTS), place = `${platform}, ${name}`;
      assert.deepEqual(read.unnamed, [], `${place}: a button in the danger color belongs into DANGER`);
      assert.deepEqual(read.undecided, [], `${place}: a label that names a loss belongs into DANGER, or into NO_LOSS with its reason`);
      assert.deepEqual(read.wrong, [], `${place}: use action-destructive, without a primary class`);
      if (platform !== 'remote' && name === 'phone access') {
        const close = await page.evaluate(readCloseRoom, LISTS);
        assert.deepEqual(close.size, ['44px', '14px', '400', '16px', '8px'], `${place}: Close room keeps its size`);
        assert.deepEqual(close.wrong, [], `${place}: Close room looks like every other destructive button`);
        for (const [theme, ratio] of close.contrast) assert.ok(ratio >= 4.5, `${place}, ${theme}: Close room ${ratio.toFixed(2)}`);
      }
      read.found.forEach(selector => found.add(selector)); read.disconnects.forEach(id => disconnects.add(id));
      if (platform !== 'remote' && name === states[0]) assert.deepEqual(await page.evaluate(readDialogs, LISTS), [], place);
    }
    assert.deepEqual(DANGER.filter(selector => found.has(selector)), platform === 'remote' ? ['[data-action="remove"]'] : DANGER, platform);
    if (platform === 'desktop') {
      assert.ok(['cast-wait-disconnect', 'ktv-host-approve'].every(id => disconnects.has(id)) && !disconnects.has('cast-open'), `the dialog's Disconnect and the assistance were there, none in the menu: ${[...disconnects]}`);
      await enter(states[0]); // Without a dialog above it.
      await checkBanner(page);
    }
    await close();
  }));
});
