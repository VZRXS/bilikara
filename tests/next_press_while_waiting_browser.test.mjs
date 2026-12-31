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
import test, {after, before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {r7Item} from './queue_r7_support.mjs';
import {watchStateReload} from './browser_state_reload.mjs';
import {mediaFixtures} from './cast_real_host_support.mjs';

const explicit = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !explicit && 'Requires the real native Host fixture';
const DOUBLE_TAP_MS = 600;
// A press that the page drops sends nothing: the case says so instead of running into its own limit.
const inTime = arrived => Promise.race([arrived, new Promise((_, reject) => setTimeout(reject, 12000, new Error('the press sent no request')).unref())]);
let alpha, files;
before(async () => { if (!skip) alpha = explicit || await buildNativeAlpha(); }, {timeout: 300000});
after(() => files?.remove());

const song = index => ({...r7Item(`A${index}`), bvid: `BV1xx411c7m${'DEFGHJ'[index]}`, aid: 10 + index, cid: 10 + index,
  selected_cids: [10 + index], video_page: 1, available_pages: [1], available_cids: [10 + index], available_durations: [120], available_parts: ['P1']});

// Songs A0, A1 and so on, all of them downloading; or, with ready, the three
// songs that the fixture publishes before the Host opens.
async function start(t, engine, {songs = 5, interval = 3, platform = 'desktop', ready = false, playable = false} = {}) {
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
  // Each Host copies the same H.264/AAC pair into its own cache.
  if (playable && !files) files = await mediaFixtures();
  const media = playable ? [files.video, files.audio] : ready ? ['video.mp4', 'audio.m4a'].map(name => path.join(home, name)) : [];
  if (!playable) for (const file of media) writeFileSync(file, 'fixture');
  if (!ready) writeFileSync(path.join(home, 'host-state.json'), JSON.stringify({schema_version: 1, state: {session_started_at: 1, updated_at: 1,
    session_played_file: 'next.json', session_users: ['A'], current_item: song(0), playlist: Array.from({length: songs - 1}, (_, index) => song(index + 1))}}));
  const environment = isolatedEnvironment(home);
  if (playable && !ready) environment.BILIKARA_NATIVE_FIXTURE_REPUBLISH = 'deferred';
  for (const key of Object.keys(environment)) if (/^(?:https?|all)_proxy$/i.test(key)) environment[key] = `http://127.0.0.1:${proxy.address().port}`;
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), ...media, ...(ready ? ['3'] : [])], environment, true);
  if (!ready) await host.api('/api/session/startup-choice', {choice: 'continue'});
  await host.api('/api/player/advance-delay', {delay_seconds: interval});
  browser = await engine.launch(playable && engine === chromium ? {args: ['--autoplay-policy=no-user-gesture-required']} : {});
  let reload;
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
    // A page that goes away gives its song back; WebKit reports that request when the reload cuts it off.
    const watched = watchStateReload(page, engine.name(), host.base, error => errors.push(error.message), ['/api/player/retire-program']);
    if (!route) reload = watched;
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
    host, page, next, current, shown, open, reload,
    // Past the time in which a second tap belongs to the song before.
    settle: () => page.waitForFunction(ms => performance.now() - songChangedAt >= ms, DOUBLE_TAP_MS),
    // The menu of a waiting song.
    playNow: async id => {
      const row = page.locator(`#playlist .song-item[data-id="${id}"]`);
      await row.locator('[data-action="toggle-menu"]').click();
      await row.locator('[data-action="play-now"]').click();
    },
    counting: id => page.waitForFunction(id => state.localAdvanceDelayDeadline > 0 && state.localAdvanceDelayItemId === id
      && state.localAdvanceDelayTimer && state.localAdvanceCountdownTimer, id),
    // Without a decoded picture the countdown can still ask for playback.
    wantsPlay: id => page.waitForFunction(id => state.data.current_item?.id === id
      && state.localShouldBePlaying && state.hostPlaybackSession?.logicalPlayIntent
      && !shouldHoldCurrentItemForTransition() && !state.localAdvanceInFlight && !state.localAdvanceRequest
      && !state.localAdvanceDelayTimer && !state.localAdvanceCountdownTimer, id),
    // Hold the request before Rust sees it, or just its answer after the commit.
    hold: async (route = 'player/next', {afterCommit = false} = {}) => {
      let release, arrived, taken = false;
      const gate = new Promise(done => { release = done; }), sent = new Promise(done => { arrived = done; });
      // Takes one request and then stays in place: Playwright lets go what other rules still hold once a rule ends.
      await page.route(`**/api/${route}`, async route => {
        if (taken) return route.fallback();
        taken = true;
        const response = afterCommit ? await route.fetch() : null;
        arrived();
        if (await gate === 'lost') await route.abort();
        else if (response) await route.fulfill({response});
        else await route.continue();
      });
      return {get sent() { return inTime(sent); }, release};
    },
  };
}
// The page holds the song back: it plays only after its countdown.
const held = page => page.evaluate(() => shouldHoldCurrentItemForTransition());
// A late answer must leave both timers and the time to start alone.
const countdown = page => page.evaluate(() => [state.localAdvanceDelayDeadline, state.localAdvanceDelayTimer, state.localAdvanceCountdownTimer]);
const stopPolling = async page => {
  await page.evaluate(() => { state.eventSource?.close(); pollHostState = async () => {}; });
  await page.waitForFunction(() => !state.statePollInFlight);
};
const nextRequests = page => {
  const asked = [];
  page.on('request', request => { if (request.url().endsWith('/api/player/next')) asked.push(request.postDataJSON()); });
  return asked;
};
const switchTrack = (host, item) => host.api('/api/player/audio-variant', {
  item_id: item.id, expected_item_incarnation_id: item.item_incarnation_id,
  variant_id: item.audio_variants.find(variant => variant.id !== item.selected_audio_variant_id).id,
});
const playing = (page, generation) => page.waitForFunction(generation => state.hostPlaybackSession?.playbackGeneration === generation
  && hostPlaybackSessionObservedPlaying() && state.hostPlaybackSession.audio.currentTime > 0, generation);
const programRefused = page => page.waitForFunction(() => !elements.nextButton.disabled
  && elements.appToast.textContent === t('hostError.songChanged') && !elements.appToast.classList.contains('hidden'));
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
    // A refusal does not say which generation. The page must not wait for its events.
    await stopPolling(page);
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

  for (const opening of [true, false]) test(`${name}: the first Next meets a restart ${opening ? 'as the page opens' : 'before playback starts'}, without an interval`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, hold, shown, reload} = await start(t, engine, {interval: 0, ready: true});
    const restart = opening ? await hold('player/restart-program') : null;
    if (restart) {
      await reload();
      await restart.sent;
      await page.evaluate(() => activateHostWorkspace('queue'));
    }
    const before = await page.evaluate(() => state.data.playback_generation);
    const press = await hold();
    await next.click(); await press.sent;
    if (restart) {
      restart.release();
      await page.waitForFunction(before => state.data.playback_generation > before, before);
    } else {
      await host.api('/api/player/restart-program', {});
    }
    press.release();
    await shown('fixture-second');
    await page.waitForFunction(() => !elements.nextButton.disabled);
    assert.equal(await current(), 'fixture-second');
  });

  for (const [interval, choice] of [[0, 'Next'], [4, 'Next'], [4, 'Play now']]) test(`${name}: switching tracks takes over from ${choice}, interval ${interval}`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, hold, counting, playNow} = await start(t, engine, {interval, ready: true, playable: interval > 0});
    const {current_item: item, playback_generation} = await host.api('/api/state');
    if (interval) await counting(item.id);
    const asked = nextRequests(page);
    const press = await hold(choice === 'Next' ? 'player/next' : 'playlist/play-now');
    if (choice === 'Next') await next.click();
    else await playNow('fixture-second');
    await press.sent;
    const changed = await switchTrack(host, item);
    assert.ok(changed.playback_generation > playback_generation);
    if (interval) {
      await page.waitForFunction(g => state.data.playback_generation === g, changed.playback_generation);
      await counting(item.id);
    }
    const running = await countdown(page);
    if (choice === 'Next') {
      press.release(); await programRefused(page);
      assert.equal(asked.length, 1);
    } else {
      // Play now binds the queue alone. Change it to refuse the delayed choice.
      await host.api('/api/playlist/move-next', {item_id: 'fixture-third', expected_queue_version: changed.queue_version});
      press.release(); await queueRefused(page);
    }
    if (interval) {
      assert.deepEqual(await countdown(page), running);
      await playing(page, changed.playback_generation);
    }
    assert.equal(await current(), item.id);
  });

  for (const waiting of [true, false]) test(`${name}: replacing files cancels Next pressed during ${waiting ? 'the download' : 'the countdown'}`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, hold, counting} = await start(t, engine, {songs: 2, playable: true, interval: 4});
    const publish = async () => {
      const before = await page.evaluate(() => state.data.playback_generation);
      host.process.stdin.write(JSON.stringify({operation: 'republish'}) + '\n');
      await page.waitForFunction(g => state.hostPlaybackSession?.playbackGeneration > g && state.hostPlaybackSession.readyCommitted, before);
      return page.evaluate(() => state.hostPlaybackSession.mediaBackend.program);
    };
    const {playback_program, queue_version} = await host.api('/api/state');
    assert.equal(playback_program.artifact_set_id, null);
    const press = await hold(), download = waiting ? await hold() : null, asked = nextRequests(page);
    if (download) { await next.click(); await download.sent; }
    const first = await publish();
    assert.ok(first.artifact_set_id);
    // Only the first delivery permits a retry. The next one replaces those files.
    if (download) download.release();
    else { await counting('A0'); await next.click(); }
    await press.sent;
    const second = await publish();
    assert.equal(second.item_incarnation_id, first.item_incarnation_id);
    assert.equal(second.selected_audio_variant_id, first.selected_audio_variant_id);
    assert.notEqual(second.artifact_set_id, first.artifact_set_id);
    await counting('A0');
    const running = await countdown(page);
    press.release(); await programRefused(page);
    assert.deepEqual(asked.map(body => body.expected_queue_version), waiting ? [queue_version, queue_version] : [queue_version]);
    assert.deepEqual(await countdown(page), running);
    await playing(page, second.playback_generation);
    assert.equal(await current(), 'A0');
  });

  test(`${name}: the new track plays to its end while the old Next is still out`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, hold, shown} = await start(t, engine, {ready: true, playable: true, interval: 0});
    const before = await host.api('/api/state');
    await playing(page, before.playback_generation);
    const press = await hold(), asked = nextRequests(page);
    await next.click(); await press.sent;
    const changed = await switchTrack(host, before.current_item);
    await playing(page, changed.playback_generation);
    await page.evaluate(() => {
      const {mediaBackend, audio} = state.hostPlaybackSession;
      return mediaBackend.seek(mediaBackend.program, audio.duration - 3);
    });
    await shown('fixture-second');
    assert.equal(asked.length, 2);
    assert.equal(asked[1].ended, true);
    assert.equal(asked[1].playback_generation, changed.playback_generation);
    assert.equal(asked[1].expected_queue_version, null);
    press.release(); await queueRefused(page);
    assert.equal(await current(), 'fixture-second');
  });

  test(`${name}: repeated changes of generation stop the retries and give the waiting song back`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle} = await start(t, engine);
    await next.click(); await shown('A1'); await settle();
    const version = await page.evaluate(() => state.data.queue_version);
    const asked = [];
    await page.route('**/api/player/next', async route => {
      asked.push(route.request().postDataJSON());
      if (asked.length <= 3) await host.api('/api/player/restart-program', {});
      await route.continue();
    });
    await next.click();
    await page.waitForFunction(() => !elements.nextButton.disabled);
    assert.equal(asked.length, 3);
    assert.equal(new Set(asked.map(body => body.playback_generation)).size, 3);
    for (const body of asked) assert.equal(body.expected_queue_version, version);
    assert.equal(await current(), 'A1');
    assert.equal(await held(page), true);
    await next.click(); await shown('A2');
  });

  test(`${name}: a press that is sent again and then lost lets the song wait again`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle, hold} = await start(t, engine);
    await next.click(); await shown('A1'); await settle();
    // The route that comes last answers first.
    const again = await hold(), press = await hold();
    await stopPolling(page);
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
    await stopPolling(page);
    // The queue changes once more while the press is on its way: it is refused, and the page says so.
    const press = await hold();
    await next.click(); await press.sent; await remove('A3');
    await page.evaluate(() => { presentationCompositionActive = () => true; renderPresentationHostSurface(); });
    const consoleNext = page.locator('#presentation-host-next');
    assert.equal(await consoleNext.isDisabled(), true);
    press.release();
    await queueRefused(page);
    assert.equal(await consoleNext.isDisabled(), false, 'the console needs no further poll');
    assert.equal(await current(), 'A1');
    assert.equal(await held(page), true, 'the song still waits for its countdown');
    await next.click(); await shown('A4');
  });

  for (const retry of [false, true]) test(`${name}: the queue refuses ${retry ? 'the retry' : 'Next'} after the waiting song has changed generation`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, settle, hold} = await start(t, engine);
    await next.click(); await shown('A1'); await settle();
    await stopPolling(page);
    const press = await hold(), refresh = retry ? await hold('state') : null, asked = nextRequests(page);
    const version = await page.evaluate(() => state.data.queue_version);
    await next.click(); await press.sent;
    const restarted = await host.api('/api/player/restart-program', {});
    // In the second case Rust refuses the generation first. The retry sees a new queue.
    if (refresh) { press.release(); await refresh.sent; }
    await host.api('/api/playlist/remove', {item_id: 'A2', expected_queue_version: restarted.queue_version});
    (refresh || press).release(); await queueRefused(page);
    assert.deepEqual(asked.map(body => body.expected_queue_version), retry ? [version, version] : [version]);
    if (retry) assert.equal(asked[1].playback_generation, restarted.playback_generation);
    assert.equal(await page.evaluate(() => state.data.playback_generation), restarted.playback_generation);
    assert.equal(await current(), 'A1');
    assert.equal(await held(page), true);
    await next.click(); await shown('A3');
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

  for (const interval of [0, 3]) test(`${name}: one poll brings both a new song and the public Remote's Next, interval ${interval}`, {skip, timeout: 60000}, async t => {
    const {host, page, current, shown} = await start(t, engine, {interval});
    // The Remote has seen A1 before the Host page's next poll.
    await stopPolling(page);
    const initial = await host.api('/api/state');
    const changed = await host.api('/api/player/next', {playback_generation: initial.playback_generation, expected_queue_version: initial.queue_version});
    assert.equal(changed.current_item.id, 'A1');
    await host.api('/api/player/control', {action: 'next-track', item_id: changed.current_item.id,
      playback_generation: changed.playback_generation, expected_queue_version: changed.queue_version});
    assert.equal(await page.evaluate(() => state.data.current_item.id), 'A0');
    await page.evaluate(() => fetchState());
    await shown('A2');
    assert.equal(await current(), 'A2');
  });

  for (const refused of [true, false]) test(`${name}: a public Next waits at the head until Play now ${refused ? 'is refused' : 'changes the song'}`, {skip, timeout: 60000}, async t => {
    const {host, page, current, shown, hold, playNow} = await start(t, engine);
    await stopPolling(page);
    const choice = await hold('playlist/play-now'), asked = nextRequests(page), acks = [];
    page.on('request', request => { if (request.url().endsWith('/api/player/control-ack')) acks.push(request.postDataJSON().seq); });
    await playNow('A3'); await choice.sent;
    const before = await host.api('/api/state');
    const changed = refused ? await host.api('/api/playlist/move-next', {item_id: 'A4', expected_queue_version: before.queue_version}) : before;
    await host.api('/api/player/control', {action: 'next-track', item_id: 'A0',
      playback_generation: changed.playback_generation, expected_queue_version: changed.queue_version});
    await page.evaluate(() => fetchState());
    const seq = await page.evaluate(() => state.data.player_control_command.seq);
    assert.ok(await page.evaluate(() => state.lastAppliedPlayerControlSeq) < seq);
    assert.equal((await host.api('/api/state')).player_control_command.seq, seq);
    assert.deepEqual(acks, []);
    assert.deepEqual(asked, []);
    const expected = refused ? 'A4' : 'A3';
    choice.release(); await shown(expected);
    assert.deepEqual(acks, refused ? [seq] : []);
    assert.deepEqual(asked.map(body => body.expected_queue_version), refused ? [changed.queue_version] : []);
    assert.equal(await current(), expected);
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

  test(`${name}: a lost Play now answer leaves the new song's countdown running`, {skip, timeout: 60000}, async t => {
    const {page, next, current, hold, counting, wantsPlay, playNow} = await start(t, engine, {interval: 5, ready: true});
    await next.click(); await counting('fixture-second');
    const answer = await hold('playlist/play-now', {afterCommit: true});
    const button = await page.locator('#playlist .song-item[data-id="fixture-third"] [data-action="play-now"]').elementHandle();
    await playNow('fixture-third'); await answer.sent; await counting('fixture-third');
    const running = await countdown(page);
    assert.ok(running.every(Boolean));
    answer.release('lost');
    // The row has left the list. Its own button still tells us when the request ended.
    await page.waitForFunction(button => !button.hasAttribute('aria-busy'), button);
    assert.deepEqual(await countdown(page), running);
    await wantsPlay('fixture-third');
    assert.equal(await current(), 'fixture-third');
  });

  for (const ready of [false, true]) test(`${name}: two refused choices leave one ${ready ? 'countdown' : 'wait for media'}`, {skip, timeout: 60000}, async t => {
    const {host, page, next, current, shown, hold, counting, wantsPlay, playNow} = await start(t, engine, {ready, interval: 5});
    const song = ready ? 'fixture-first' : 'A1';
    if (ready) await counting(song);
    else { await next.click(); await shown(song); }
    const first = await hold('playlist/play-now');
    await playNow(ready ? 'fixture-second' : 'A3'); await first.sent;
    const second = await hold('playlist/play-now');
    await playNow(ready ? 'fixture-third' : 'A4'); await second.sent;
    const expected_queue_version = (await host.api('/api/state')).queue_version;
    if (ready) await host.api('/api/playlist/move-next', {item_id: 'fixture-third', expected_queue_version});
    else await host.api('/api/playlist/remove', {item_id: 'A2', expected_queue_version});
    second.release();
    await page.waitForFunction(() => document.querySelectorAll('[data-action="play-now"][aria-busy="true"]').length === 1);
    if (ready) await counting(song);
    const running = await countdown(page);
    if (ready) assert.ok(running.every(Boolean));
    first.release(); await queueRefused(page);
    assert.equal(await current(), song);
    assert.equal(await held(page), true);
    assert.deepEqual(await countdown(page), running);
    if (ready) await wantsPlay(song);
  });

  test(`${name}: a second choice keeps a pause made after the first choice`, {skip, timeout: 60000}, async t => {
    const {host, page, hold, playNow} = await start(t, engine, {ready: true, playable: true, interval: 1});
    await playing(page, (await host.api('/api/state')).playback_generation);
    const first = await hold('playlist/play-now');
    await playNow('fixture-second'); await first.sent;
    await page.evaluate(() => {
      const {mediaBackend} = state.hostPlaybackSession;
      return mediaBackend.pause(mediaBackend.program);
    });
    await page.waitForFunction(() => !state.hostPlaybackSession.logicalPlayIntent && state.hostPlaybackSession.audio.paused);
    const second = await hold('playlist/play-now');
    await playNow('fixture-third'); await second.sent;
    second.release('lost'); first.release('lost');
    await page.waitForFunction(() => !document.querySelector('[data-action="play-now"][aria-busy="true"]'));
    assert.deepEqual(await page.evaluate(() => [state.localShouldBePlaying, state.hostPlaybackSession.logicalPlayIntent]), [false, false]);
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
