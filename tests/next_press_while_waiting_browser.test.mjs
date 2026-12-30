// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Next and Play now, pressed while the current song still waits for its media or
// for its countdown. The shipped pages on a real native Host whose downloads hang: it
// reaches the network through a proxy that never answers.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {r7Item} from './queue_r7_support.mjs';

const explicit = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !explicit && 'Requires the real native Host fixture';
const DOUBLE_TAP_MS = 600;
// A press that the page drops sends nothing: the case says so instead of running into its own limit.
const inTime = arrived => Promise.race([arrived, new Promise((_, reject) => setTimeout(reject, 12000, new Error('the press sent no request')).unref())]);
let alpha;
before(async () => { if (!skip) alpha = explicit || await buildNativeAlpha(); }, {timeout: 300000});

const song = index => ({...r7Item(`A${index}`), bvid: `BV1xx411c7m${'DEFGHJ'[index]}`, aid: 10 + index, cid: 10 + index,
  selected_cids: [10 + index], video_page: 1, available_pages: [1], available_cids: [10 + index], available_durations: [120], available_parts: ['P1']});

// Songs A0, A1 and so on, all of them downloading; or, with ready, the three
// songs that the fixture publishes before the Host opens.
async function start(t, engine, {songs = 5, interval = 3, platform = 'desktop', ready = false} = {}) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/next-press-')), sockets = new Set(), errors = [];
  const proxy = net.createServer(socket => { sockets.add(socket); socket.on('error', () => {}); socket.resume(); });
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      for (const socket of sockets) socket.destroy();
      proxy.close();
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  await new Promise(done => proxy.listen(0, '127.0.0.1', done));
  // No case waits for a decoded picture.
  const media = ready ? ['video.mp4', 'audio.m4a'].map(name => path.join(home, name)) : [];
  for (const file of media) writeFileSync(file, 'fixture');
  if (!ready) writeFileSync(path.join(home, 'host-state.json'), JSON.stringify({schema_version: 1, state: {session_started_at: 1, updated_at: 1,
    session_played_file: 'next.json', session_users: ['A'], current_item: song(0), playlist: Array.from({length: songs - 1}, (_, index) => song(index + 1))}}));
  const environment = isolatedEnvironment(home);
  for (const key of Object.keys(environment)) if (/^(?:https?|all)_proxy$/i.test(key)) environment[key] = `http://127.0.0.1:${proxy.address().port}`;
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), ...media, ...(ready ? ['3'] : [])], environment, true);
  if (!ready) await host.api('/api/session/startup-choice', {choice: 'continue'});
  await host.api('/api/player/advance-delay', {delay_seconds: interval});
  browser = await engine.launch();
  const open = async (route = '') => {
    const context = await browser.newContext({viewport: platform === 'desktop' ? {width: 1280, height: 800} : {width: 393, height: 844}, hasTouch: platform !== 'desktop', locale: 'zh-CN'});
    if (!route) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
    await context.route('**/*', async request => {
      const url = new URL(request.request().url());
      if (url.origin !== host.base) return request.abort();
      if (!route && url.pathname === '/') {
        const response = await request.fetch();
        return request.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', `data-host-platform="${platform}"`)});
      }
      return request.continue();
    });
    const page = await context.newPage();
    page.setDefaultTimeout(12000);
    page.on('pageerror', error => errors.push(error.message));
    const restarted = route ? null : page.waitForResponse(response => response.url().endsWith('/api/player/restart-program'));
    await page.goto(host.base + route);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.current_item);
    // The time of the last change of song, kept by the test itself: it does not rest on what it checks.
    await page.evaluate(() => {
      let data = state.data;
      window.songChangedAt = -Infinity;
      Object.defineProperty(state, 'data', {configurable: true, enumerable: true, get: () => data, set(value) {
        if (value?.current_item?.item_incarnation_id !== data?.current_item?.item_incarnation_id) window.songChangedAt = performance.now();
        data = value;
      }});
    });
    // An opening Host page gives the song a new generation. The cases begin after it.
    if (restarted) await page.waitForFunction(generation => state.data.playback_generation >= generation, (await (await restarted).json()).data.playback_generation);
    return page;
  };
  t.after(() => assert.deepEqual(errors, []));
  const page = await open();
  await page.evaluate(() => activateHostWorkspace('queue'));
  const next = page.locator('#next-button');
  const current = async () => (await host.api('/api/state')).current_item?.id ?? null;
  const shown = id => page.waitForFunction(id => (state.data.current_item?.id ?? null) === id, id);
  return {
    host, page, next, current, shown, open,
    // Past the time in which a second tap belongs to the song before.
    settle: () => page.waitForFunction(ms => performance.now() - songChangedAt >= ms, DOUBLE_TAP_MS),
    // The menu of a waiting song.
    playNow: async id => {
      const row = page.locator(`#playlist .song-item[data-id="${id}"]`);
      await row.locator('[data-action="toggle-menu"]').click();
      await row.locator('[data-action="play-now"]').click();
    },
    counting: id => page.waitForFunction(id => state.localAdvanceDelayDeadline > 0 && state.localAdvanceDelayItemId === id, id),
    // Holds the next press between the page and the Host.
    hold: async (route = 'player/next') => {
      let release, arrived;
      const gate = new Promise(done => { release = done; }), sent = new Promise(done => { arrived = done; });
      await page.route(`**/api/${route}`, async route => { arrived(); if (await gate === 'lost') await route.abort(); else await route.continue(); }, {times: 1});
      return {get sent() { return inTime(sent); }, release};
    },
  };
}
// The page holds the song back: it plays only after its countdown.
const held = page => page.evaluate(() => shouldHoldCurrentItemForTransition());
// The first tap changes the song; the ones that follow at once were still meant for the song that left.
// Their time counts from the change that the page saw, however slow the machine is.
const tapFast = page => page.evaluate(async ms => {
  const song = state.data.current_item.id, wait = () => new Promise(done => setTimeout(done, 20));
  elements.nextButton.click();
  for (const end = performance.now() + 12000; state.data.current_item.id === song || elements.nextButton.disabled; await wait()) {
    if (performance.now() > end) throw new Error('the first tap changed nothing');
  }
  for (; performance.now() - songChangedAt < ms; await wait()) elements.nextButton.click();
}, DOUBLE_TAP_MS / 2);
const queueRefused = page => page.waitForFunction(() => elements.appToast.textContent === t('remote.queueChanged')
  && !elements.appToast.classList.contains('hidden') && !document.querySelector('#next-button[aria-busy="true"], [data-action="play-now"][aria-busy="true"]'));

for (const engine of [chromium, webkit]) {
  const name = engine.name();

  test(`${name}: Next leaves a song that is still downloading, one song a press`, {skip, timeout: 60000}, async t => {
    const {page, next, current, shown, settle} = await start(t, engine);
    await next.click(); await shown('A1'); await settle();
    assert.equal(await page.evaluate(() => state.data.current_item.cache_status !== 'ready'), true);
    assert.equal(await held(page), true);
    // Only a person may skip it: an end that is reported again does not.
    assert.equal(await page.evaluate(() => handleLocalPlaybackEnded('media-ended')), false);
    assert.equal(await current(), 'A1');
    await tapFast(page); await settle();
    assert.equal(await current(), 'A2');
    assert.equal(await held(page), true);
    await next.click(); await shown('A3');
  });

  test(`${name}: a press that meets a new generation of the waiting song still skips exactly one song`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle, hold} = await start(t, engine);
    await next.click(); await shown('A1'); await settle();
    const before = await page.evaluate(() => state.data.playback_generation);
    const press = await hold();
    // A download that ends under the press does the same: another generation, and
    // a refusal that does not say which. The page must not wait for its events.
    await page.evaluate(() => { state.eventSource?.close(); pollHostState = async () => {}; });
    await next.click(); await press.sent; await host.api('/api/player/restart-program', {}); press.release();
    await shown('A2'); await settle();
    assert.equal(await current(), 'A2');
    // The first request was for a generation that had gone.
    assert.ok(await page.evaluate(() => state.data.playback_generation) > before + 1);
  });

  test(`${name}: a press that meets a new generation during the countdown skips the song too`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, settle, hold, counting} = await start(t, engine, {interval: 8, ready: true});
    // A page that has just opened gives the first song a new generation as well.
    await next.click(); await counting('fixture-second'); await settle();
    const press = await hold();
    await next.click(); await press.sent; await host.api('/api/player/restart-program', {}); press.release();
    await counting('fixture-third');
    assert.equal(await current(), 'fixture-third');
  });

  test(`${name}: a press that is sent again and then lost lets the song wait again`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle, hold} = await start(t, engine);
    await next.click(); await shown('A1'); await settle();
    // The route that comes last answers first.
    const again = await hold(), press = await hold();
    await page.evaluate(() => { state.eventSource?.close(); pollHostState = async () => {}; });
    await next.click(); await press.sent; await host.api('/api/player/restart-program', {}); press.release();
    await again.sent; again.release('lost');
    await page.waitForFunction(() => elements.nextButton.getAttribute('aria-busy') !== 'true');
    assert.equal(await current(), 'A1');
    assert.equal(await held(page), true);
    await next.click(); await shown('A2');
  });

  test(`${name}: each waiting song has one request at a time, also while an older answer is late`, {skip, timeout: 60000}, async t => {
    const {page, next, current, shown, settle} = await start(t, engine), asked = [], gate = () => { let open; return {opened: new Promise(done => { open = done; }), open}; };
    const late = gate(), sent = gate(), press = gate();
    // The first answer is late, the second request stays on its way.
    await page.route('**/api/player/next', async route => {
      asked.push(route.request().postDataJSON().playback_generation);
      if (asked.length === 1) { const response = await route.fetch(); await late.opened; return route.fulfill({response}); }
      if (asked.length === 2) { sent.open(); await press.opened; }
      return route.continue();
    });
    // The Host's events bring the next song before the answer does.
    await next.click(); await shown('A1'); await settle();
    // Other ways than the button, which is still busy, ask twice in one moment.
    await page.evaluate(() => { window.presses = [requestNextTrack(), requestNextTrack()]; });
    await inTime(sent.opened); late.open();
    await page.waitForFunction(() => elements.nextButton.getAttribute('aria-busy') !== 'true');
    // The late answer of the older press does not free the newer one.
    assert.equal(await page.evaluate(() => requestNextTrack()), false);
    press.open();
    assert.deepEqual(await page.evaluate(() => Promise.all(window.presses)), [true, false]);
    assert.equal(await current(), 'A2');
    assert.equal(new Set(asked).size, 2);
    assert.equal(asked.length, 2);
  });

  test(`${name}: a queue that others change while the song waits decides what comes next`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle, hold} = await start(t, engine);
    const remove = async id => host.api('/api/playlist/remove', {item_id: id, expected_queue_version: (await host.api('/api/state')).queue_version});
    await next.click(); await shown('A1'); await settle();
    await remove('A2');
    await page.waitForFunction(() => state.data.playlist[0].id === 'A3');
    // The queue changes once more while the press is on its way: it is refused, and the page says so.
    const press = await hold();
    await next.click(); await press.sent; await remove('A3'); press.release();
    await queueRefused(page);
    assert.equal(await current(), 'A1');
    assert.equal(await held(page), true, 'the song still waits for its countdown');
    await next.click(); await shown('A4');
  });

  test(`${name}: Next works during the countdown, and a lost press starts it again`, {skip, timeout: 60000}, async t => {
    const {page, next, current, settle, hold, counting} = await start(t, engine, {interval: 8, ready: true});
    await next.click(); await counting('fixture-second'); await settle();
    const press = await hold();
    await next.click(); await press.sent; press.release('lost');
    await page.waitForFunction(() => document.getElementById('next-button').getAttribute('aria-busy') !== 'true');
    await counting('fixture-second');
    assert.equal(await current(), 'fixture-second');
    // Two ways to press Next in one moment ask once.
    let asked = 0;
    page.on('request', request => { asked += request.url().endsWith('/api/player/next'); });
    assert.deepEqual(await page.evaluate(() => Promise.all([requestNextTrack(), requestNextTrack()])), [true, false]);
    await counting('fixture-third');
    assert.equal(await current(), 'fixture-third');
    assert.equal(asked, 1);
  });

  test(`${name}: without an interval a double tap and a held key skip one song each`, {skip, timeout: 60000}, async t => {
    const {page, next, current, shown, settle} = await start(t, engine, {interval: 0});
    await tapFast(page); await settle();
    assert.equal(await current(), 'A1');
    await next.focus();
    for (let step = 0; step < 14; step++) { await page.keyboard.down('Enter'); await page.waitForTimeout(60); }
    await page.keyboard.up('Enter'); await settle();
    assert.equal(await current(), 'A2');
    await next.click(); await shown('A3');
  });

  test(`${name}: Next on a waiting last song ends the queue`, {skip, timeout: 60000}, async t => {
    const {page, next, current, shown, settle} = await start(t, engine, {songs: 2});
    await next.click(); await shown('A1'); await settle();
    await next.click(); await shown(null);
    assert.equal(await current(), null);
    assert.deepEqual(await page.evaluate(() => [state.localAdvanceInFlight, state.pendingSongTransitionOverlayData]), [false, null]);
  });

  test(`${name}: every other way to skip works while the song waits`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle, open} = await start(t, engine, {songs: 6, platform: 'android'});
    await next.click(); await shown('A1'); await settle();
    // The transport of the stage, as two screens show it.
    await page.evaluate(() => { presentationCompositionActive = () => true; renderPresentationHostSurface(); });
    assert.equal(await page.locator('#presentation-host-next').isDisabled(), false);
    await page.evaluate(() => handlePresentationHostControl('next', elements.presentationHostNext)); await shown('A2'); await settle();
    // The media key of a WebKit shell.
    assert.equal(await page.evaluate(() => { tauriWebKitMediaSession = () => ({setActionHandler() {}}); return handleTauriMediaSessionAction('nexttrack'); }), true);
    await shown('A3'); await settle();
    // A public Remote leaves a command that the Host page carries out.
    const {current_item: {id: item_id}, playback_generation, queue_version} = await host.api('/api/state');
    await host.api('/api/player/control', {action: 'next-track', item_id, playback_generation, expected_queue_version: queue_version});
    await shown('A4'); await settle();
    // A Remote in the same network asks Rust itself, and the Host follows.
    const remote = await open('/remote');
    await remote.evaluate(() => sendPlayerNext()); await shown('A5');
    assert.equal(await current(), 'A5');
  });

  test(`${name}: Play now takes the chosen song while another waits, also right after a change`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, hold, playNow} = await start(t, engine, {songs: 6});
    const asked = [];
    page.on('request', request => { if (request.url().endsWith('/api/playlist/play-now')) asked.push(request.postDataJSON().item_id); });
    await next.click(); await shown('A1');
    // The 600 ms after a change are about Next: a song that is named was meant.
    await page.evaluate(() => { state.currentSongChangedAt = performance.now() + 60000; });
    await playNow('A3'); await shown('A3');
    assert.equal(await held(page), true);
    // Pressed twice, and given another generation of the waiting song meanwhile, it is still asked for once.
    const press = await hold('playlist/play-now');
    await page.evaluate(() => {
      const button = document.querySelector('#playlist .song-item[data-id="A4"] [data-action="play-now"]');
      button.click(); button.click(); button.dispatchEvent(new MouseEvent('click', {bubbles: true}));
    });
    await press.sent; await host.api('/api/player/restart-program', {});
    // Only a person may do this: the end of a song stays held back.
    assert.equal(await page.evaluate(() => handleLocalPlaybackEnded('media-ended')), false);
    press.release(); await shown('A4');
    assert.deepEqual(asked, ['A3', 'A4']);
    assert.equal(await current(), 'A4');
    assert.deepEqual((await host.api('/api/state')).playlist.map(item => item.id), ['A2', 'A5']);
  });

  test(`${name}: Play now during the countdown, and what a lost press leaves behind`, {skip, timeout: 60000}, async t => {
    const {page, next, current, hold, counting, playNow} = await start(t, engine, {interval: 8, ready: true});
    await next.click(); await counting('fixture-second');
    const press = await hold('playlist/play-now');
    await playNow('fixture-third'); await press.sent; press.release('lost');
    await page.waitForFunction(() => !document.querySelector('[data-action="play-now"][aria-busy="true"]'));
    await counting('fixture-second');
    assert.equal(await current(), 'fixture-second');
    await page.evaluate(() => document.querySelector('#playlist .song-item[data-id="fixture-third"] [data-action="play-now"]').click());
    await counting('fixture-third');
    assert.equal(await current(), 'fixture-third');
  });

  test(`${name}: Play now is refused for a queue that others have changed, and the song waits on`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, hold, playNow} = await start(t, engine);
    await next.click(); await shown('A1');
    const press = await hold('playlist/play-now');
    await playNow('A3'); await press.sent;
    await host.api('/api/playlist/remove', {item_id: 'A2', expected_queue_version: (await host.api('/api/state')).queue_version});
    press.release(); await queueRefused(page);
    assert.equal(await current(), 'A1');
    assert.equal(await held(page), true);
    await page.evaluate(() => document.querySelector('#playlist .song-item[data-id="A3"] [data-action="play-now"]').click());
    await shown('A3');
  });

  test(`${name}: every other way to choose a song works while one waits`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, open, playNow} = await start(t, engine, {songs: 6, platform: 'android'});
    await next.click(); await shown('A1');
    // The same menu on a phone.
    await playNow('A3'); await shown('A3');
    // A Remote in the same network asks Rust itself, and the Host follows.
    const remote = await open('/remote');
    await remote.locator('#queue-list [data-action="play-now"][data-id="A4"]').evaluate(button => button.click());
    await shown('A4');
    assert.equal(await held(page), true);
    // Dragged down the list, the waiting song gives way to the first one and keeps its request.
    await page.evaluate(() => deferCurrentSong({item_id: 'A4', expected_item_incarnation_id: state.data.current_item.item_incarnation_id,
      playback_generation: state.data.playback_generation, expected_playlist_item_ids: state.data.playlist.map(item => item.id), index: 0}));
    await shown('A2');
    assert.equal(await current(), 'A2');
    assert.deepEqual((await host.api('/api/state')).playlist.map(item => item.id), ['A4', 'A5']);
    assert.equal(await page.evaluate(() => state.localAdvanceInFlight), false);
  });
}
