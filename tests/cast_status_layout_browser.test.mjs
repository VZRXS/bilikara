// Actual Rust HTTP/SSE Host. The line about an output that needs attention is in
// the player heading; its appearance must re-measure the persistent stage at once.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

let alpha;
before(async () => { if (process.platform === 'linux') alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 300000});

test('desktop cast notice re-measures the stage without a page switch', {
  skip: process.platform !== 'linux' && 'Linux rendered browser evidence', timeout: 180000,
}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-cast-status-layout-'));
  let host, browser;
  t.after(async () => { try { if (browser) await browser.close(); } finally { try { if (host) await host.close(); } finally { rmSync(home, {recursive: true, force: true}); } } });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await chromium.launch({headless: true});
  const context = await browser.newContext({viewport: {width: 1440, height: 900}});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async r => {
    const url = new URL(r.request().url()); if (url.origin !== host.base) return r.abort();
    if (url.pathname === '/') {
      const response = await r.fetch();
      return r.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return r.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.goto(host.base);
  await page.waitForFunction(() => state.hasValidStateResponse);
  await page.evaluate(() => { window.keptMedia = [...document.querySelectorAll('video,audio')]; });
  const frames = () => page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(resolve)))));
  // Deliver the receiver state through the ordinary snapshot path, as SSE does.
  const cast = (output, song) => page.evaluate(({output, song}) => {
    const snapshot = structuredClone(state.data);
    // Newer than any idle Host refresh, so a later poll cannot replace the fixture output.
    snapshot.revision += 1000;
    snapshot.state_revision += 1000;
    snapshot.media_output = output ? {...snapshot.media_output, ...output} : {...snapshot.media_output,
      target: 'local', requested_target: 'local', authorized: false, status: 'local'};
    // A song made up here has no program of the Host: only its layout is under test.
    if (song) { fetchState = async () => false; state.eventSource?.close(); snapshot.current_item = song; snapshot.playback_mode = 'local'; state.data = snapshot; }
    else if (!acceptHostStateSnapshot(snapshot)) throw new Error('fixture snapshot was rejected');
    render();
  }, {output, song});
  const sample = () => page.evaluate(() => {
    const rect = n => { const r = n.getBoundingClientRect(); return {x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), bottom: Math.round(r.bottom)}; };
    const tray = elements.stageControlTray, console = document.querySelector('[data-media-output-notice]');
    return {columns: document.documentElement.dataset.hostColumns, layout: elements.appShell.dataset.stageControlsLayout,
      mode: elements.appShell.dataset.stageMode, open: state.stageControlTrayOpen,
      frameVar: elements.playerPanel.style.getPropertyValue('--stage-frame-block-size'),
      regionVar: elements.playerPanel.style.getPropertyValue('--stage-control-region-block-size'),
      head: rect(elements.playerPanel.querySelector('.panel-head')), title: rect(elements.currentTitle), frame: rect(elements.playerFrame), tray: rect(tray),
      toggle: rect(elements.stageControlsToggle), toggleVisible: elements.stageControlsToggle.getClientRects().length > 0
        && getComputedStyle(elements.stageControlsToggle).visibility === 'visible',
      panel: rect(elements.playerPanel), consoleVisible: !console.hidden && console.getBoundingClientRect().height > 0,
      trayOpacity: getComputedStyle(tray).opacity, trayHidden: tray.hidden,
      same: keptMedia.every(n => n.isConnected && document.getElementById(n.id) === n)};
  });
  const check = async (label, expectConsole, expected) => {
    await frames();
    const observed = await sample();
    // Switching pages re-runs exactly this measurement. The observed layout must already match it.
    await page.evaluate(() => measurePersistentStage());
    const fresh = await sample();
    const context = JSON.stringify({label, observed, fresh});
    assert.equal(observed.consoleVisible, expectConsole, context);
    assert.deepEqual(observed, fresh, `stale stage measurement after the cast status changed: ${context}`);
    assert.ok(observed.same, `media nodes are preserved: ${context}`);
    // Every sample asserts its geometry; an unexpected layout fails instead of skipping the checks.
    assert.equal(observed.columns, expected.columns, `column mode: ${context}`);
    assert.ok(expected.layouts.includes(observed.layout), `controls layout ${observed.layout} not in ${expected.layouts}: ${context}`);
    assert.ok(observed.frame.h > 0 && observed.frame.y >= observed.head.bottom - 1, `player stays below the heading: ${context}`);
    if (observed.layout === 'popup') {
      // Compact desktop: the reachable tray entry sits below the player inside the panel, the tray stays closed.
      assert.equal(observed.open, false, context);
      assert.ok(observed.toggleVisible && observed.toggle.h > 0, `popup controls entry is visible: ${context}`);
      assert.ok(observed.toggle.y >= observed.frame.bottom - 1, `controls entry stays below the player: ${context}`);
      assert.ok(observed.toggle.bottom <= observed.panel.bottom + 1, `controls entry stays inside the stage panel: ${context}`);
    } else {
      assert.equal(observed.trayHidden, false, context);
      assert.ok(observed.tray.h > 0, `inline controls are visible: ${context}`);
      assert.equal(observed.trayOpacity, '1', `inline controls are opaque: ${context}`);
      assert.ok(observed.tray.y >= observed.frame.bottom - 1, `controls stay below the player: ${context}`);
      assert.ok(observed.tray.bottom <= observed.panel.bottom + 1, `controls stay inside the stage panel: ${context}`);
    }
  };
  const inline = ['inline-natural', 'inline-scrollable'];
  // Desktop admission per size: 1440/1366 two columns keep inline controls; shorter or compact stages may use the popup entry.
  const sizes = [
    [1440, 900, {columns: 'two', layouts: inline}],
    [1366, 768, {columns: 'two', layouts: inline}],
    // 1280x720 keeps two columns; the taller cast heading legitimately leaves too little height for inline controls.
    [1280, 720, {columns: 'two', layouts: [...inline, 'popup']}],
    [900, 700, {columns: 'compact', layouts: [...inline, 'popup']}],
    [700, 600, {columns: 'compact', layouts: [...inline, 'popup']}],
  ];
  for (const [width, height, expected] of sizes) {
    await page.setViewportSize({width, height});
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      await cast(null);
      await check(`${width}x${height} ${theme} idle`, false, expected);
      // Authorized and requested, before the receiver owns playback: only the heading changes.
      await cast({target: 'local', requested_target: 'purek', authorized: true, can_manage: true, status: 'waiting', waiting_reason: 'song'});
      await check(`${width}x${height} ${theme} waiting for the receiver`, true, expected);
      await cast(null);
      await check(`${width}x${height} ${theme} waiting cleared`, false, expected);
      await cast({target: 'purek', requested_target: 'purek', authorized: true, can_manage: true, status: 'waiting', waiting_reason: 'song'});
      await check(`${width}x${height} ${theme} connected`, true, expected);
      await cast({target: 'purek', requested_target: 'purek', authorized: true, can_manage: true, status: 'streaming'});
      await check(`${width}x${height} ${theme} playing needs no notice`, false, expected);
      await cast({target: 'purek', requested_target: 'purek', authorized: true, can_manage: true, status: 'error', last_error: 'purek_output_codec'});
      await check(`${width}x${height} ${theme} failure`, true, expected);
      await cast(null);
      await check(`${width}x${height} ${theme} disconnected`, false, expected);
    }
  }
  // The transport row appears with the output. The stage and the controls make room for it, never the song title.
  const track = (id, page) => ({id, page, label: id, audio_url: `/media/${id}.m4a`});
  const song = {id: 'long', item_incarnation_id: 'long', display_title: 'YOASOBI「夜に駆ける」 Official Music Video', requester_name: 'Alice',
    cache_status: 'ready', available_pages: [1, 2], audio_variants: [track('a', 1), track('b', 2)], selected_audio_variant_id: 'a'};
  for (const [width, height] of [[1280, 720], [1100, 760], [1024, 768], [900, 700], [700, 600]]) {
    await page.setViewportSize({width, height});
    await cast(null, song); await frames();
    await cast({target: 'purek', requested_target: 'purek', authorized: true, can_manage: true, status: 'streaming', pipeline_level: 'L2'}, song); await frames();
    const seen = await sample();
    assert.ok(seen.title.h > 0 && seen.title.bottom <= seen.frame.y, `the song title stays above the player: ${JSON.stringify({width, height, ...seen})}`);
  }
  assert.deepEqual(errors, []);
});
