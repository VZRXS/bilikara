// Text buttons have two shapes, by where they stand (AGENTS.md §5.3): a square
// for an action of its own, a pill for a small action beside a row's content.
// This reads every text button of the Host and the Remote, hidden ones too, and
// in the states that hide or build controls (hidden_states_support.mjs), so a
// new one in some third style fails here instead of being noticed later. The
// same reading covers the triggers of the top bar and on the picture, the
// switches and the fields of dialogs.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {CLIENTS, readAudience, readEveryState} from './hidden_states_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
// Not text buttons in this sense, each with a role of its own.
const OTHER_ROLES = [
  // Parts of a segmented control, of the rail or of the dock.
  '[role="tab"]', '.mode-button', '.work-rail-button', '#android-host-dock button', '.android-page-tabs button', '.request-mode-back', '.remote-request-secondary-back',
  // One level up in a browse path: only the chevron, the word is its accessible name.
  '.tag-browser-back', '#follow-browse-back', '#favlist-browse-back', '#sources-follow-back',
  // Number steps with the reset beside them, and values that open an editor.
  '[class*="-step-button"]', '[class*="-reset-button"]:not(.cache-data-reset-button)', '[data-volume-step]', '[data-volume-reset]', '[class*="volume-value"]',
  // Round transport controls and icons that carry a countdown or a sign.
  '.player-transport-button', '#presentation-host-controls button', '.banner-close', '.icon-close', '#native-session-dismiss', '#dismiss-backup-button', '.critical-banner-region button',
  // Rows that open a page or a section, names that open details, choices in lists.
  '.android-menu-row', '.remote-menu-section-toggle', '.cast-device-toggle', '#binding-video-toggle', '#binding-audio-toggle', '.internet-remote-disclosure', '[data-catalog-tool]',
  '.playback-dock *', '#playback-dock', '.playback-dock-summary', '[class*="category"] button', '[class*="cover"]', '[data-catalog-category]', '.song-detail-bilibili-link', '[class*="letter"]',
  '.presentation-display-option', '.local-video-card',
  // Glyphs of the window frame.
  '.window-control-button',
  // Menu triggers of the top bar: squares with bold text.
  '#remote-mini-trigger', '#presentation-settings-toggle', '#cache-settings-toggle', '#stage-controls-toggle', '#presentation-output-button', '#network-status-button', '#controller-exit',
];

const read = others => {
  const result = {buttons: [], keys: [], triggers: [], switches: [], fields: [], tags: {}, pushed: [], backs: []};
  const outlined = style => parseFloat(style.borderTopWidth) > 0 && !/^(transparent|rgba\(.*, 0\))$/.test(style.borderTopColor);
  // Keys of a value: the steps of delay, volume and pitch, and the reset beside them.
  for (const node of document.querySelectorAll('[class*="-step-button"], [class*="-reset-button"]:not(.cache-data-reset-button), [data-volume-step], [data-volume-reset]')) {
    const style = getComputedStyle(node);
    result.keys.push({name: node.id || node.className, text: node.textContent.trim(), outlined: outlined(style), size: style.fontSize, weight: style.fontWeight});
  }
  // One level up: the same circle everywhere, in a path and in the Settings of a phone.
  for (const node of document.querySelectorAll('.tag-browser-back, #follow-browse-back, #favlist-browse-back, #sources-follow-back, html[data-host-layout="portrait"] .android-settings-back')) {
    const {width, height, borderTopLeftRadius} = getComputedStyle(node);
    result.backs.push(`${width} ${height} ${borderTopLeftRadius}`);
  }
  // An icon alone is in the middle: the room for a label beside it would push it aside.
  for (const node of document.querySelectorAll('.ui-icon:empty')) {
    const {marginInlineStart, marginInlineEnd} = getComputedStyle(node, '::before');
    if (marginInlineStart !== marginInlineEnd) result.pushed.push(node.id || node.className);
  }
  // The tag of a singer in a row, alone and in the dock of the Remote.
  for (const [place, box] of [['row', 'queue-item'], ['alone', ''], ['dock', 'playback-dock-requester']]) {
    const row = document.createElement('div'), tag = document.createElement('span');
    row.className = box; tag.className = 'requester-meta'; tag.textContent = 'Singer'; row.append(tag); document.body.append(row);
    const {lineHeight, paddingTop, paddingLeft, fontSize, fontWeight, borderTopLeftRadius, borderTopWidth, boxShadow, cursor} = getComputedStyle(tag);
    result.tags[place] = [lineHeight, `${paddingTop} ${paddingLeft}`, `${fontSize} ${fontWeight}`, borderTopLeftRadius, borderTopWidth, boxShadow, cursor].join(' | ');
    row.remove();
  }
  const name = node => node.id || node.className || node.name || node.textContent.trim();
  for (const node of document.querySelectorAll('button, a:is(.primary-button, .secondary-button, .ghost-button, .toolbar-button, .next-button)')) {
    const text = node.textContent.replace(/\s+/g, '');
    if (!/[\p{L}\p{N}]/u.test(text) || text === 'i' || others.some(selector => node.matches(selector))) continue;
    const hidden = node.hidden; node.hidden = false;
    const style = getComputedStyle(node), label = [...node.querySelectorAll('span')].find(span => span.textContent.trim() && !span.closest('svg')) || node, type = getComputedStyle(label);
    // Some keep a large transparent target around the visible pill.
    const shape = style.backgroundColor === 'rgba(0, 0, 0, 0)' && label !== node && type.borderTopLeftRadius === '999px' ? type : style;
    result.buttons.push({name: name(node), text: text.slice(0, 16), height: shape.height === 'auto' ? shape.minHeight : shape.height, minHeight: shape.minHeight,
      radius: shape.borderTopLeftRadius, size: type.fontSize, weight: type.fontWeight, outlined: outlined(style)});
    node.hidden = hidden;
  }
  // Icons alone count too: they stand beside the others.
  for (const node of document.querySelectorAll('.top-controls button, #player-fullscreen-button, #android-fullscreen-remote-button, #remote-menu-toggle, #remote-mode-exit, #controller-exit')) {
    if (node.closest('.cache-panel, .remote-mini-popover')) continue;
    const hidden = node.hidden; node.hidden = false;
    const style = getComputedStyle(node), label = node.querySelector('.presentation-output-exit-label, .fullscreen-exit-hover-label');
    result.triggers.push({name: name(node), height: [style.height, style.minHeight].includes('44px') ? '44px' : style.height, radius: style.borderTopLeftRadius,
      opacity: node.disabled ? '1' : style.opacity, label: label ? `${getComputedStyle(label).fontSize} ${getComputedStyle(label).fontWeight}` : '14px 700'});
    node.hidden = hidden;
  }
  for (const node of document.querySelectorAll('.cache-preview-switch, .cache-hires-switch, .presentation-output-switch')) {
    const style = getComputedStyle(node), thumb = getComputedStyle(node.firstElementChild);
    result.switches.push({name: name(node.closest('label') || node), size: `${style.width} ${style.height}`, thumb: `${thumb.width} ${thumb.height}`});
  }
  // Fields of a dialog have no shell around them, except numbers; the compact lists of a cast device are pills.
  for (const node of document.querySelectorAll(':is(dialog, .selection-modal, .binding-sheet, .confirm-popover, .blacklist-search-form) :is(input, select), .remote-past-names')) {
    if (['checkbox', 'radio', 'file', 'range', 'hidden'].includes(node.type) || node.closest('.cast-device-options, .result-pager-input, .av-sync-input-wrap, .remote-input-wrap') || node.matches('.gatcha-scope-select')) continue;
    const style = getComputedStyle(node);
    result.fields.push({name: name(node), height: [style.height, style.minHeight].includes('44px') ? '44px' : style.height, radius: style.borderTopLeftRadius, size: style.fontSize, weight: style.fontWeight});
  }
  return result;
};

test('every text button is a square or a pill', {skip: process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux', timeout: 240000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Button shapes '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  const pill = button => button.radius === '999px';
  const tag = height => `${height} | 0px 8px | 12px 400 | 999px | 0px | none | auto`;
  const check = (place, {buttons, keys, triggers, switches, fields, tags, pushed, backs}) => {
    assert.deepEqual(backs.filter(back => back !== '44px 44px 50%'), [], `${place}: one level up is a 44px circle`);
    assert.deepEqual(pushed, [], `${place}: an icon without a label is in the middle of its button`);
    assert.deepEqual(tags, {row: tag('26px'), alone: tag('26px'), dock: tag('18px')}, `${place}: the tag of a singer is information, not a button`);
    const odd = buttons.filter(button => pill(button)
      ? !(button.height === '32px' && button.size === '12px' && button.weight === '700')
      : !(button.radius === '14px' && button.size === '16px' && button.weight === '400' && [button.height, button.minHeight].includes('44px')));
    assert.deepEqual(odd, [], `${place}: use the pill or the square of ui-surfaces.css, or name the role in this test`);
    assert.deepEqual(keys.filter(key => !key.outlined || key.weight !== '700'), [], `${place}: a key that changes a value has an outline and bold text`);
    // On a live picture, of the camera or of a song, an edge keeps a button visible on any color. The way back
    // to the Host stands with the triggers of the top bar.
    assert.deepEqual(buttons.filter(button => button.outlined && !/^(ktv-(\w+-)?(camera-settings|zoom)|player-fullscreen-button|remote-mode-exit)$/.test(button.name)), [], `${place}: only the keys of a value have an outline`);
    assert.deepEqual(triggers.filter(trigger => trigger.height !== '44px' || trigger.radius !== '14px' || trigger.opacity !== '1' || trigger.label !== '14px 700'), [],
      `${place}: a trigger of the top bar or on the picture is a 44px square with 14px corners`);
    assert.deepEqual(switches.filter(({size, thumb}) => size !== '48px 30px' || thumb !== '24px 24px'), [], `${place}: use the shared switch of ui-surfaces.css`);
    assert.deepEqual(fields.filter(field => field.height !== '44px' || field.radius !== '14px' || field.size !== '16px' || field.weight !== '400'), [], `${place}: use the ordinary field`);
  };
  for (const client of CLIENTS) {
    for (const [state, page] of await readEveryState(browser, host, client, read, OTHER_ROLES)) {
      const place = `${client[1]}, ${state}`;
      check(place, page);
      assert.ok(page.buttons.length > 25, `${place}: ${page.buttons.length}`);
      assert.ok(page.buttons.some(pill) && page.buttons.some(button => !pill(button)) && page.triggers.length && page.switches.length && page.fields.length, place);
    }
  }
  for (const [state, page] of await readAudience(browser, host, read, OTHER_ROLES)) {
    check(`audience, ${state}`, page);
    assert.deepEqual(page.triggers.map(trigger => trigger.name), ['controller-exit']);
  }
});
