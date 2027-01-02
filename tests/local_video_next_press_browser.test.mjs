// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Next and Play now on a local video that is not ready: its preparation failed, its
// first files arrive at that moment, or this device cannot play them. The shipped
// pages on a real Host that splits real files.
// next_press_while_waiting_browser.test.mjs has the same for songs from the network.
import assert from 'node:assert/strict';
import {copyFileSync, readdirSync, renameSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';
import {waitFor} from './native_host_support.mjs';
import {generateTimed, openPage, playbackHost} from './local_video_playback_support.mjs';

const skip = !process.env.BILIKARA_TEST_LIBAV_COMPANION && 'BILIKARA_TEST_LIBAV_COMPANION is not set';
const DOUBLE_TAP_MS = 600;

// A is left for B, whose files and original are gone or stay; C, D and E follow.
async function start(t, engine, {interval, fails = true}) {
  const fixture = await playbackHost(t, async (home, source) => {
    await generateTimed(path.join(source, 'whole.mkv'), {seconds: 30});
    copyFileSync(path.join(source, 'whole.mkv'), path.join(source, 'moved.mkv'));
  });
  const {host} = fixture, moved = path.join(fixture.home, 'source', 'moved.mkv');
  await host.api('/api/player/advance-delay', {delay_seconds: interval});
  const browser = await engine.launch(engine === chromium ? {args: ['--autoplay-policy=no-user-gesture-required']} : {}), errors = [];
  t.after(async () => { await browser.close(); assert.deepEqual(errors, []); });
  const open = async route => {
    const page = await openPage(browser, host, {viewport: {width: 1280, height: 800}});
    page.setDefaultTimeout(12000);
    page.on('pageerror', error => errors.push(error.message));
    const restarted = route ? null : page.waitForResponse(response => response.url().endsWith('/api/player/restart-program'));
    await page.goto(host.base + (route || ''));
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.current_item);
    // An opening Host page gives the song a new generation. The cases begin after it.
    if (restarted) await page.waitForFunction(generation => state.data.playback_generation >= generation, (await (await restarted).json()).data.playback_generation);
    return page;
  };
  const add = async name => { const id = await fixture.addLocal(name); await fixture.ready(id); return id; };
  await add('whole.mkv');
  const page = await open();
  await page.evaluate(() => activateHostWorkspace('queue'));
  const waiting = await add('moved.mkv');
  const status = async wanted => waitFor(async () => (await fixture.items()).find(item => item.id === waiting)?.cache_status === wanted, `B is ${wanted}`, 30000);
  // Only the song that follows is prepared ahead.
  const rest = [await fixture.addLocal('whole.mkv'), await fixture.addLocal('whole.mkv'), await fixture.addLocal('whole.mkv')];
  await page.waitForFunction(id => state.data.playlist.at(-1)?.id === id, rest.at(-1));
  const shown = (id, on = page) => on.waitForFunction(id => state.data.current_item?.id === id, id);
  const settle = () => page.waitForFunction(ms => performance.now() - state.currentSongChangedAt >= ms, DOUBLE_TAP_MS);
  const next = page.locator('#next-button');
  // Hold one request before Rust sees it.
  const hold = async (on, route = 'player/next') => {
    let release, arrived, taken = false;
    const gate = new Promise(done => { release = done; }), sent = new Promise(done => { arrived = done; });
    await on.route(`**/api/${route}`, async request => {
      if (taken) return request.fallback();
      taken = true; arrived();
      if (await gate === 'lost') await request.abort(); else await request.continue();
    });
    return {release, get sent() { return Promise.race([sent, new Promise((_, no) => setTimeout(no, 12000, new Error('the press sent no request')).unref())]); }};
  };
  const asked = [];
  page.on('request', request => { if (request.url().endsWith('/api/player/next')) asked.push(request.postDataJSON()); });
  if (fails) {
    // The Host finds the group gone when the song's turn comes and prepares it
    // again, which fails without the original.
    renameSync(moved, moved + '.away');
    const {artifact_set_id} = (await fixture.items()).find(item => item.id === waiting);
    const group = readdirSync(fixture.home, {recursive: true}).filter(name => path.basename(name) === artifact_set_id);
    assert.equal(group.length, 1);
    rmSync(path.join(fixture.home, group[0]), {recursive: true});
  }
  await settle(); await next.click(); await shown(waiting);
  if (fails) {
    await status('failed');
    await page.waitForFunction(() => state.data.current_item.cache_status === 'failed' && !state.data.playback_program.artifact_set_id);
  }
  await settle();
  asked.length = 0;
  return {fixture, host, page, next, waiting, rest, open, shown, settle, hold, asked, status,
    current: async () => (await fixture.state()).current_item?.id ?? null,
    queue: async () => (await fixture.state()).playlist.map(item => item.id),
    // The original is back and somebody asks for the song again.
    prepare: async () => {
      renameSync(moved + '.away', moved);
      const {current_item: item} = await fixture.state();
      await host.api('/api/cache/retry', {item_id: item.id, expected_item_incarnation_id: item.item_incarnation_id, force: true});
      await status('ready');
    },
    playNow: async id => {
      const row = page.locator(`#playlist .song-item[data-id="${id}"]`);
      await row.locator('[data-action="toggle-menu"]').click();
      await row.locator('[data-action="play-now"]').click();
    },
    plays: id => page.waitForFunction(id => {
      const {video, audio} = state.hostPlaybackSession || {};
      return state.data.current_item?.id === id && video && audio && !video.paused && !audio.paused && audio.currentTime > .2;
    }, id, {timeout: 20000}),
  };
}

for (const engine of [chromium, webkit]) for (const interval of [0, 3]) {
  const name = `${engine.name()}, interval ${interval}`;

  test(`${name}: quick presses leave a local song whose preparation failed, one song at a time`, {skip, timeout: 90000}, async t => {
    const {page, rest, current, queue, settle, asked, plays} = await start(t, engine, {interval});
    await page.evaluate(async ms => {
      const song = state.data.current_item.id, wait = () => new Promise(done => setTimeout(done, 20));
      elements.nextButton.click();
      for (const end = performance.now() + 12000; state.data.current_item.id === song || elements.nextButton.disabled; await wait()) {
        if (performance.now() > end) throw new Error('the first tap changed nothing');
      }
      for (; performance.now() - state.currentSongChangedAt < ms; await wait()) elements.nextButton.click();
    }, DOUBLE_TAP_MS / 2);
    await settle();
    assert.equal(await current(), rest[0]);
    assert.deepEqual(await queue(), rest.slice(1));
    assert.equal(asked.length, 1);
    await plays(rest[0]);
  });

  test(`${name}: a press that meets the first files of a local song skips that song alone`, {skip, timeout: 90000}, async t => {
    const {page, next, rest, current, queue, shown, settle, hold, asked, prepare} = await start(t, engine, {interval});
    const before = await page.evaluate(() => [state.data.playback_generation, state.data.playback_program.artifact_set_id]);
    assert.equal(before[1], null);
    const press = await hold(page);
    await next.click(); await press.sent;
    await prepare();
    await page.waitForFunction(generation => state.data.playback_generation > generation, before[0]);
    press.release();
    await shown(rest[0]); await settle();
    assert.equal(await current(), rest[0]);
    assert.deepEqual(await queue(), rest.slice(1));
    assert.equal(asked.length, 2, 'refused for the old generation and sent once more');
    assert.equal(asked[0].expected_queue_version, asked[1].expected_queue_version);
  });

  test(`${name}: the Host and two Remotes press at once and one song goes`, {skip, timeout: 90000}, async t => {
    const {page, next, waiting, rest, open, current, queue, shown, settle, hold} = await start(t, engine, {interval});
    const remotes = [await open('/remote'), await open('/remote')], held = [];
    for (const remote of remotes) await shown(waiting, remote);
    for (const on of [...remotes, page]) held.push(await hold(on));
    // Every one of them has seen the same song when it presses.
    const presses = remotes.map(remote => remote.evaluate(() => sendPlayerNext()));
    await next.click();
    for (const press of held) await press.sent;
    for (const press of held) press.release();
    await Promise.all(presses);
    for (const on of [...remotes, page]) await shown(rest[0], on);
    await page.waitForFunction(() => !state.localAdvanceRequest && !elements.nextButton.disabled); await settle();
    assert.equal(await current(), rest[0]);
    assert.deepEqual(await queue(), rest.slice(1));
  });

  test(`${name}: Play now leaves a local song that waits, also while its files arrive`, {skip, timeout: 90000}, async t => {
    const {page, rest, current, queue, shown, hold, prepare, playNow, plays} = await start(t, engine, {interval});
    const press = await hold(page, 'playlist/play-now');
    await playNow(rest[1]); await press.sent;
    await prepare(); press.release();
    await shown(rest[1]);
    assert.equal(await current(), rest[1]);
    assert.deepEqual(await queue(), [rest[0], rest[2]]);
    await plays(rest[1]);
  });
}

for (const engine of [chromium, webkit]) for (const restarted of [false, true]) {
  test(`${engine.name()}: a local song that turns out unplayable while Next is out ${restarted ? 'does not swallow the press' : 'gets no countdown back'}`, {skip, timeout: 90000}, async t => {
    const {fixture, host, page, next, waiting, rest, current, shown, settle, hold} = await start(t, engine, {interval: 8, fails: false});
    // Its files go after the Host has checked them, and the page learns it late.
    const {artifact_set_id} = (await fixture.state()).current_item;
    let gone; const gate = new Promise(done => { gone = done; });
    await page.route(url => url.pathname.includes(artifact_set_id), async route => { await gate; await route.fulfill({status: 404}); });
    await host.api('/api/player/restart-program', {});
    await page.waitForFunction(id => state.localAdvanceDelayItemId === id && state.localAdvanceDelayTimer
      && !state.hostPlaybackSession.readyCommitted, waiting);
    const press = await hold(page);
    await next.click(); await press.sent;
    gone();
    const panel = page.locator('.local-playback-rejected');
    await panel.waitFor();
    if (restarted) {
      await host.api('/api/player/restart-program', {});
      press.release(); await shown(rest[0]); await settle();
      assert.equal(await current(), rest[0]);
      return;
    }
    press.release('lost');
    await page.waitForFunction(() => !state.localAdvanceRequest && !elements.nextButton.disabled);
    assert.deepEqual(await page.evaluate(() => [shouldHoldCurrentItemForTransition(), hasLocalAdvanceDelayOverlay(), state.localAdvanceInFlight]), [false, false, false]);
    assert.equal(await panel.isVisible(), true);
    assert.equal(await current(), waiting);
    // The way on that stands on the stage; a held Enter counts once.
    await panel.locator('.next-button').focus();
    for (let step = 0; step < 12; step++) { await page.keyboard.down('Enter'); await page.waitForTimeout(60); }
    await page.keyboard.up('Enter');
    await shown(rest[0]); await settle();
    assert.equal(await current(), rest[0]);
  });
}
