// Remote playback-sheet volume -/+ (shared volume-control.js steps) against the
// real native Host: 10% snapping, the 500% / receiver 100% limits, merged
// rapid writes, the shared mute rule, one 44px row and no hover-only styling.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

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

const minus = page => page.locator('#remote-volume-panel [data-volume-inline-step="-1"]');
const plus = page => page.locator('#remote-volume-panel [data-volume-inline-step="1"]');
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

test('Remote volume -/+ share one 44px row with mute, slider and value without hover-only styling', {skip, timeout: 90000}, async t => {
  const {page} = await open(t);
  const layout = await page.evaluate(() => {
    const row = document.querySelector('#remote-volume-panel .remote-setting-controls');
    const box = n => { const r = n.getBoundingClientRect(); return {l: r.left, r: r.right, w: r.width, h: r.height, cy: r.top + r.height / 2}; };
    const parts = [document.getElementById('remote-volume-mute-button'), row.querySelector('[data-volume-inline-step="-1"]'),
      row.querySelector('.volume-range-wrap'), row.querySelector('[data-volume-inline-step="1"]'), document.getElementById('remote-volume-value')];
    return {boxes: parts.map(box), row: box(row), className: parts[1].className, labels: [parts[1].getAttribute('aria-label'), parts[3].getAttribute('aria-label')]};
  });
  const [mute, down, range, up, value] = layout.boxes;
  for (const step of [down, up]) assert.deepEqual([Math.round(step.w), Math.round(step.h)], [44, 44]);
  assert.ok(layout.boxes.every(b => Math.abs(b.cy - mute.cy) <= 1), JSON.stringify(layout.boxes));
  assert.ok(mute.r <= down.l && down.r <= range.l && range.r <= up.l && up.r <= value.l, 'mute, -, slider, +, value in order');
  assert.ok(range.w >= 80, `the slider keeps a usable width at 360px (${range.w}px)`);
  assert.ok(value.r <= layout.row.r + 0.5);
  assert.match(layout.className, /remote-step-button/);
  assert.deepEqual(layout.labels, await page.evaluate(() => [t('player.volumeDecrease'), t('player.volumeIncrease')]));
  // §5.3: volume steps share the delay steps' 16px type and theme-aware 1px outline.
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const roles = await page.evaluate(() => {
      const look = n => { const s = getComputedStyle(n); return {width: s.borderTopWidth, style: s.borderTopStyle, color: s.borderTopColor, size: s.fontSize}; };
      return {steps: [...document.querySelectorAll('#remote-volume-panel .volume-inline-step')].map(look),
        delay: look(document.querySelector('#remote-av-sync-panel .remote-step-button'))};
    });
    for (const step of roles.steps) {
      assert.deepEqual([step.width, step.style, step.size], ['1px', 'solid', '16px'], theme + ' ' + JSON.stringify(roles));
      assert.equal(step.color, roles.delay.color, theme + ' volume and delay steps share the outline color');
    }
    assert.equal(roles.delay.size, '16px');
  }
  await page.evaluate(() => applyTheme('light'));
  // Compare settled styles only: a theme change starts color transitions, so
  // wait for the button's animations to finish and two reads to agree.
  const style = () => plus(page).evaluate(async n => {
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
  await plus(page).hover();
  assert.equal(await style(), before, 'Remote has no hover-only styling');
});

test('Remote volume -/+ snap to 10%, merge rapid presses and follow the shared limits and mute rule', {skip, timeout: 90000}, async t => {
  const {page, host, writes} = await open(t);
  await setServerVolume(page, host, 53);
  assert.equal((await written(page, async () => {
    await plus(page).click();
    assert.equal(await shown(page), '60%');
  })).volume_percent, 60);
  await setServerVolume(page, host, 53);
  assert.equal((await written(page, async () => {
    await minus(page).click();
    assert.equal(await shown(page), '50%');
  })).volume_percent, 50);

  // Rapid presses step from the latest local value and persist once.
  await setServerVolume(page, host, 50);
  writes.length = 0;
  await written(page, async () => {
    await plus(page).evaluate(n => { n.click(); n.click(); n.click(); });
    assert.equal(await shown(page), '80%');
  });
  await page.waitForFunction(() => state.data?.player_settings?.volume_percent === 80);
  assert.equal(writes.length, 1, JSON.stringify(writes));
  assert.equal(writes[0].volume_percent, 80);

  // Beyond 100% up to the Rust limit of 500%.
  await setServerVolume(page, host, 100);
  assert.equal((await written(page, async () => {
    await plus(page).click();
    assert.equal(await shown(page), '110%');
  })).volume_percent, 110);
  await setServerVolume(page, host, 500);
  assert.equal(await plus(page).isDisabled(), true);
  assert.equal(await minus(page).isDisabled(), false);

  // A nonzero result unmutes; reaching 0 keeps the mute state.
  await setServerVolume(page, host, 30, true);
  const unmuted = await written(page, () => plus(page).click());
  assert.deepEqual([unmuted.volume_percent, unmuted.is_muted], [40, false]);
  await setServerVolume(page, host, 10, true);
  const silent = await written(page, () => minus(page).click());
  assert.deepEqual([silent.volume_percent, silent.is_muted], [0, true]);
  await setServerVolume(page, host, 0, true);
  assert.equal(await minus(page).isDisabled(), true);
});

test('Remote volume -/+ stop at 100% while a DLNA receiver owns the volume', {skip, timeout: 90000}, async t => {
  const {page} = await open(t);
  assert.deepEqual(await page.evaluate(() => [BilikaraVolumeControl.snapStep(95, 1, 100), BilikaraVolumeControl.snapStep(100, 1, 100)]), [100, 100]);
  await page.evaluate(() => {
    state.eventSource?.close();
    fetchState = async () => false;
    state.data.media_output = {target: 'purek', volume_control: 'receiver', receiver_volume: {level: {percent: 100, muted: false}, connection: 'fixture'}};
    renderRemoteVolumeControls(frontendPlaybackMode(state.data?.playback_mode), state.data?.player_settings);
  });
  assert.equal(await shown(page), '100%');
  assert.equal(await plus(page).isDisabled(), true);
  assert.equal(await minus(page).isDisabled(), false);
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
  await page.locator('#remote-volume-value').tap();
  const panel = page.locator('.volume-adjust-popover[open]');
  await panel.waitFor({state:'visible'});
  await panel.evaluate(node => Promise.allSettled(node.getAnimations().map(a => a.finished)));
  const start = await panel.boundingBox();
  for (const step of [10,10,10,-10,-10,-10]) {
    await panel.locator('[data-volume-step="' + step + '"]').tap();
    const box = await panel.boundingBox();
    assert.ok(Math.abs(box.x-start.x) <= 2 && Math.abs(box.y-start.y) <= 2, JSON.stringify({start,box}));
  }
  assert.equal(await page.evaluate(() => getComputedStyle(document.documentElement).touchAction), 'manipulation');
});
