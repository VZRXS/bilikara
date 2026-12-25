// The Remote playback sheet's volume row (shared volume-control.js) against the
// real native Host: the slider and the buttons display, exact 5% and 1% steps,
// the 500% / receiver 100% limits, merged rapid writes, the shared mute rule,
// 44px targets and no hover-only styling.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {historySettled} from './remote_history_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
let alpha;
before(async () => { if (!skip) alpha = alphaBinary || await buildNativeAlpha(); }, {timeout: 300000});

async function open(t) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Remote volume 中文 & '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally {
      try { await host?.close(); }
      finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Alice'});
  browser = await chromium.launch({headless: true});
  const context = await browser.newContext({viewport: {width: 360, height: 740}, hasTouch: true});
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [], writes = [];
  page.on('pageerror', error => errors.push(error.message));
  page.on('request', request => {
    if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/player/volume') writes.push(request.postDataJSON());
  });
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  await page.waitForFunction(() => !state.remoteIdentityChecking);
  await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Alice', claim: true})));
  await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  await page.evaluate(() => { setLanguage('zh'); openPlaybackSheet({animate: false}); });
  await page.locator('#remote-volume-panel').scrollIntoViewIfNeeded();
  return {page, host, writes};
}

const step = (page, amount) => page.locator(`#remote-volume-panel [data-volume-inline-step="${amount}"]`);
const display = page => page.locator('#remote-volume-panel .volume-control').getAttribute('data-volume-display');
async function openEditor(page) {
  await page.locator('#remote-volume-value').tap();
  const panel = page.locator('.volume-adjust-popover[open]');
  await panel.waitFor({state: 'visible'});
  await panel.evaluate(node => Promise.allSettled(node.getAnimations().map(a => a.finished)));
  return panel;
}
async function closeEditor(page) {
  await page.locator('.volume-adjust-popover [data-volume-close]').tap();
  await page.waitForFunction(() => !document.querySelector('.volume-adjust-popover').open);
}
const shown = page => page.locator('#remote-volume-value').textContent();
async function setServerVolume(page, host, percent, muted = false) {
  await host.api('/api/player/volume', {volume_percent: percent, is_muted: muted, expected_item_incarnation_id: ''});
  await page.waitForFunction(([percent, muted]) => {
    state.remoteSettingsEchoSuppressUntil = 0;
    return state.data?.player_settings?.volume_percent === percent && Boolean(state.data?.player_settings?.is_muted) === muted;
  }, [percent, muted]);
  await page.evaluate(() => renderRemoteVolumeControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings));
}
// Resolves with the body of the one volume write the action causes, after the
// Host has answered it, so no write can arrive after the next assertion.
async function written(page, action) {
  const response = page.waitForResponse(r => r.request().method() === 'POST'
    && new URL(r.url()).pathname === '/api/player/volume');
  await action();
  return (await response).request().postDataJSON();
}

test('Remote volume offers a slider or four 44px buttons, and keeps the choice of this device', {skip, timeout: 90000}, async t => {
  const {page} = await open(t);
  const layout = () => page.evaluate(() => {
    const row = document.querySelector('#remote-volume-panel .remote-setting-controls');
    const box = n => { const r = n.getBoundingClientRect(); return {l: r.left, r: r.right, w: r.width, h: r.height, cy: r.top + r.height / 2}; };
    const shown = n => n.getClientRects().length ? box(n) : null;
    return {row: box(row), overflow: row.scrollWidth - row.clientWidth, mute: box(document.getElementById('remote-volume-mute-button')),
      slider: shown(row.querySelector('.volume-range-wrap')), value: box(document.getElementById('remote-volume-value')),
      steps: [...row.querySelectorAll('[data-volume-inline-step]')].map(n => ({...shown(n), text: n.textContent, label: n.getAttribute('aria-label')})),
      help: document.querySelector('#remote-volume-panel [data-volume-default-help]').textContent};
  });
  // Remotes had buttons before the choice existed, so they start with them.
  assert.equal(await display(page), 'buttons');
  const buttons = await layout();
  assert.equal(buttons.slider, null, 'the buttons take the place of the slider');
  assert.deepEqual(buttons.steps.map(b => b.text), ['-5', '-1', '+1', '+5']);
  assert.deepEqual(buttons.steps.map(b => b.label), await page.evaluate(() => ['Down5', 'Down1', 'Up1', 'Up5'].map(key => t('player.volume' + key))));
  const inOrder = boxes => boxes.every((b, i) => !i || boxes[i - 1].r <= b.l + 0.5);
  assert.ok(buttons.steps.every(b => b.w >= 44 && Math.round(b.h) === 44), JSON.stringify(buttons.steps));
  assert.ok(inOrder([buttons.mute, ...buttons.steps, buttons.value]), JSON.stringify(buttons));
  assert.ok([...buttons.steps, buttons.value].every(b => Math.abs(b.cy - buttons.mute.cy) <= 1), 'one row at 360px');
  assert.ok(buttons.overflow <= 0 && buttons.value.r <= buttons.row.r + 0.5);
  assert.equal(buttons.help, await page.evaluate(() => t('player.volumeBoostHelpButtons')));

  // Four targets do not fit beside mute and the value at 320px.
  await page.setViewportSize({width: 320, height: 700});
  const narrow = await layout();
  assert.ok(narrow.steps.every(b => b.w >= 44 && Math.round(b.h) === 44 && b.cy > narrow.mute.cy + 40), JSON.stringify(narrow.steps));
  assert.ok(Math.abs(narrow.value.cy - narrow.mute.cy) <= 1 && narrow.value.r <= narrow.row.r + 0.5 && narrow.overflow <= 0, JSON.stringify(narrow));
  await page.setViewportSize({width: 360, height: 740});

  // The switch has its own section under everything else, on the panel's axis.
  const panel = await openEditor(page), toggle = panel.locator('[data-volume-display-switch]');
  assert.equal(await toggle.isChecked(), true);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    const frame = await panel.evaluate(node => {
      const box = n => n.getBoundingClientRect(), outer = box(node), track = box(node.querySelector('.volume-display-row .cache-preview-switch'));
      const label = box(node.querySelector('.volume-display-row [data-i18n]')), row = node.querySelector('.volume-display-row');
      return {text: row.textContent.trim(), left: label.left - outer.left, right: outer.right - track.right, bottom: outer.bottom - track.bottom,
        height: box(row).height, clear: track.left - label.right, last: node.querySelector('form > section:last-of-type').contains(row)};
    });
    assert.equal(frame.text, await page.evaluate(() => t('player.volumeButtons')));
    assert.ok(frame.last && frame.height === 44 && frame.clear >= 4, `${language} ${JSON.stringify(frame)}`);
    assert.ok(Math.abs(frame.left - frame.right) <= 1 && Math.abs(frame.bottom - frame.right) <= 1, `${language}: equal insets ${JSON.stringify(frame)}`);
  }
  await page.evaluate(() => setLanguage('zh'));
  await panel.locator('.volume-display-row').tap();
  assert.equal(await toggle.isChecked(), false);
  assert.equal(await panel.isVisible(), true, 'choosing a display keeps the editor open');
  await closeEditor(page);
  const slider = await layout();
  assert.ok(slider.steps.every(b => b.w === undefined), 'the slider display has no buttons beside the slider');
  assert.ok(slider.slider.w >= 180 && inOrder([slider.mute, slider.slider, slider.value]), JSON.stringify(slider));
  assert.equal(slider.help, await page.evaluate(() => t('player.volumeBoostHelp')));
  await historySettled(page);
  await page.reload();
  await page.waitForFunction(() => document.querySelector('#remote-volume-panel .volume-control'));
  assert.equal(await display(page), 'slider', 'the choice survives a reload');
});

test('Remote volume buttons share the delay steps\' look without hover-only styling', {skip, timeout: 90000}, async t => {
  const {page} = await open(t);
  // §5.3: volume steps share the delay steps' 16px type and theme-aware 1px outline.
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const roles = await page.evaluate(() => {
      const look = n => { const s = getComputedStyle(n); return {width: s.borderTopWidth, style: s.borderTopStyle, color: s.borderTopColor, size: s.fontSize}; };
      const fill = selector => getComputedStyle(document.querySelector(selector)).backgroundColor;
      return {steps: [...document.querySelectorAll('#remote-volume-panel [data-volume-inline-step], #remote-key-shift-panel .remote-step-button')].map(look),
        mute: look(document.querySelector('#remote-volume-mute-button')), delay: look(document.querySelector('#remote-av-sync-panel .remote-step-button')),
        // Nothing to reset and nothing to lock.
        off: ['#remote-av-sync-panel .remote-reset-button:disabled', '#remote-key-shift-panel .remote-reset-button:disabled', '#remote-av-sync-panel .remote-lock-button:disabled'].map(fill)};
    });
    for (const step of roles.steps) {
      assert.deepEqual([step.width, step.style, step.size], ['1px', 'solid', '16px'], theme + ' ' + JSON.stringify(roles));
      assert.equal(step.color, roles.delay.color, theme + ' volume, key and delay steps share the outline color');
    }
    assert.equal(roles.mute.color, roles.delay.color, theme + ' the mute button has the outline of the steps');
    assert.equal(new Set(roles.off).size, 1, theme + ' disabled buttons share one fill ' + JSON.stringify(roles.off));
    assert.equal(roles.delay.size, '16px');
  }
  await page.evaluate(() => applyTheme('light'));
  // Compare settled styles only: a theme change starts color transitions, so
  // wait for the button's animations to finish and two reads to agree.
  const style = () => step(page, 1).evaluate(async n => {
    const read = () => { const s = getComputedStyle(n); return [s.backgroundColor, s.borderColor, s.color, s.transform, s.boxShadow].join('|'); };
    let previous = null;
    for (let i = 0; i < 40; i++) {
      await Promise.all(n.getAnimations().map(animation => animation.finished.catch(() => {})));
      const current = read();
      if (current === previous) return current;
      previous = current;
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    throw new Error('style did not settle: ' + previous);
  });
  const before = await style();
  await step(page, 1).hover();
  assert.equal(await style(), before, 'Remote has no hover-only styling');
});

test('Remote volume buttons step exactly, merge rapid presses and follow the shared limits and mute rule', {skip, timeout: 90000}, async t => {
  const {page, host, writes} = await open(t);
  for (const [from, amount, to] of [[53, 5, 58], [53, 1, 54], [53, -1, 52], [53, -5, 48], [3, -5, 0], [98, 5, 103]]) {
    await setServerVolume(page, host, from);
    assert.equal((await written(page, async () => {
      await step(page, amount).click();
      assert.equal(await shown(page), to + '%');
    })).volume_percent, to, `${from}% ${amount}`);
  }
  // Rapid presses step from the latest local value and persist once.
  await setServerVolume(page, host, 50);
  writes.length = 0;
  await written(page, async () => {
    await step(page, 5).evaluate(n => { n.click(); n.click(); n.click(); });
    await step(page, -1).evaluate(n => n.click());
    assert.equal(await shown(page), '64%');
  });
  await page.waitForFunction(() => state.data?.player_settings?.volume_percent === 64);
  assert.equal(writes.length, 1, JSON.stringify(writes));
  assert.equal(writes[0].volume_percent, 64);

  // Up to the Rust limit of 500%.
  await setServerVolume(page, host, 498);
  assert.equal((await written(page, () => step(page, 5).click())).volume_percent, 500);
  await setServerVolume(page, host, 500);
  assert.deepEqual(await Promise.all([-5, -1, 1, 5].map(n => step(page, n).isDisabled())), [false, false, true, true]);

  // A nonzero result unmutes; reaching 0 keeps the mute state.
  await setServerVolume(page, host, 30, true);
  const unmuted = await written(page, () => step(page, 1).click());
  assert.deepEqual([unmuted.volume_percent, unmuted.is_muted], [31, false]);
  await setServerVolume(page, host, 4, true);
  const silent = await written(page, () => step(page, -5).click());
  assert.deepEqual([silent.volume_percent, silent.is_muted], [0, true]);
  await setServerVolume(page, host, 0, true);
  assert.deepEqual(await Promise.all([-5, -1, 1, 5].map(n => step(page, n).isDisabled())), [true, true, false, false]);

  // The editor and the slider follow the same rule, as on the Host.
  await setServerVolume(page, host, 30, true);
  const editor = await openEditor(page);
  const edited = await written(page, () => editor.locator('[data-volume-step="10"]').tap());
  assert.deepEqual([edited.volume_percent, edited.is_muted], [40, false]);
  await editor.locator('.volume-display-row').tap();
  await closeEditor(page);
  await setServerVolume(page, host, 30, true);
  const slid = await written(page, () => page.locator('#remote-volume-slider').evaluate(n => {
    n.value = '55'; n.dispatchEvent(new Event('input', {bubbles: true}));
  }));
  assert.deepEqual([slid.volume_percent, slid.is_muted], [55, false]);
});

test('Remote volume buttons stop at 100% while a DLNA receiver owns the volume', {skip, timeout: 90000}, async t => {
  const {page, writes} = await open(t);
  const receive = percent => page.evaluate(percent => {
    state.data.media_output = {target: 'purek', volume_control: 'receiver', receiver_volume: {level: {percent, muted: false}, connection: 'fixture'}};
    renderRemoteVolumeControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  }, percent);
  await page.evaluate(() => { state.eventSource?.close(); fetchState = async () => false; });
  await receive(100);
  assert.equal(await shown(page), '100%');
  assert.deepEqual(await Promise.all([-5, -1, 1, 5].map(n => step(page, n).isDisabled())), [false, false, true, true]);
  assert.equal(await page.locator('#remote-volume-panel [data-volume-default-help]').textContent(), await page.evaluate(() => t('mediaOutput.volumeReceiverHelp')));
  await receive(97);
  writes.length = 0;
  await step(page, 5).click();
  await page.waitForFunction(() => true);
  await assert.doesNotReject(async () => { for (let i = 0; i < 40 && !writes.length; i++) await page.waitForTimeout(50); });
  assert.equal(writes[0]?.volume_percent, 100, JSON.stringify(writes));
});

test('Remote volume editor stays anchored across 100% and back on touch', {skip, timeout:90000}, async t => {
  const {page,host} = await open(t);
  const help = page.locator('[aria-describedby="remote-volume-info"]');
  await help.tap();
  const bubble = page.locator('#remote-volume-info');
  await bubble.waitFor();
  const padding = await bubble.evaluate(node => {
    const style = getComputedStyle(node);
    const first = node.querySelector('[data-volume-default-help]').getBoundingClientRect();
    return {
      top: first.top - node.getBoundingClientRect().top - parseFloat(style.borderTopWidth),
      padding: style.padding,
      line: parseFloat(style.lineHeight),
    };
  });
  assert.equal(padding.padding, '10px 14px');
  assert.ok(Math.abs(padding.top - 10) < padding.line / 2, JSON.stringify(padding));
  await help.tap();
  await setServerVolume(page, host, 80);
  const panel = await openEditor(page);
  const start = await panel.boundingBox();
  for (const amount of [10,10,10,-10,-10,-10]) {
    await panel.locator('[data-volume-step="' + amount + '"]').tap();
    const box = await panel.boundingBox();
    assert.ok(Math.abs(box.x-start.x) <= 2 && Math.abs(box.y-start.y) <= 2, JSON.stringify({start,box}));
  }
  assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).touchAction), 'manipulation');
  // Safari starts over at every scroll container, so each must say it again.
  assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('body *')].filter(node => {
    const style = getComputedStyle(node);
    return /auto|scroll/.test(style.overflowX + style.overflowY) && style.touchAction === 'auto';
  }).map(node => node.id || node.className)), []);
});
