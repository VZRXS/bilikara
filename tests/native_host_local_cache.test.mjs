import assert from 'node:assert/strict';
import { test } from 'node:test';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, statSync, writeFileSync } from 'node:fs';
import { open } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { spawn, spawnSync } from 'node:child_process';
import { setTimeout as delay } from 'node:timers/promises';
import { createHash } from 'node:crypto';
import path from 'node:path';
import { chromium } from 'playwright';
import { root, runNative } from './desktop_construction_support.mjs';
import { buildNativeHost, buildNativeHostTests } from './native_runtime_artifacts.mjs';
import { HttpClient, RunningHost, isolatedEnvironment, removeAfterHosts, waitFor } from './native_host_support.mjs';
import { csvRows } from './native_export_support.mjs';
import { coverPng } from './local_video_cover_support.mjs';
import { addFolder, folders, offer, removeFolder, requestSong, scanned, search, share } from './local_video_host_support.mjs';
import { cases, generate, generateAll, generateLocalOnly, phoneVideo } from './local_video_cache_fixtures.mjs';

async function add(host, file_id, body) {
  return { item_id: await requestSong(host, file_id, body) };
}
const stateOf = host => host.api('/api/state');
const expectError = (code, status) => error =>
  error.status === status && error.data?.code === code && error.data.error === code;

function inventory(source) {
  return readdirSync(source).sort().map(name => {
    const file = path.join(source, name);
    const { ino, nlink, mode, mtimeNs } = statSync(file, { bigint: true });
    return { name, ino, nlink, mode, mtimeNs, digest: createHash('sha256').update(readFileSync(file)).digest('hex') };
  });
}

async function fixture(t, prepare, added = true) {
  const home = mkdtempSync(path.join(realpathSync.native(tmpdir()), 'local-cache-test-'));
  let host, original;
  t.after(async () => {
    if (!host) return;
    await host.close();
    assert.deepEqual(inventory(source), original);
    assert.equal(host.outputContains('ROOT_PRIVATE_CACHE'), false);
    assert.equal(host.outputContains('holes.mkv'), false);
  });
  removeAfterHosts(t, home);
  const data = path.join(home, 'data'), source = path.join(home, 'ROOT_PRIVATE_CACHE');
  mkdirSync(data);
  mkdirSync(source);
  writeFileSync(path.join(data, '.bilikara-desktop-rust-preview'), 'desktop-rust-preview-v1\n');
  for (const [name, value] of Object.entries({
    'native-library-defaults.json': { schema_version: 1 },
    'gatcha_uids.json': { schema_version: 2, uids: [], profiles: {} },
    'gatcha_cache.json': { schema_version: 3, uids: {}, profiles: {} },
    'gatcha_favlist.json': { schema_version: 2, folders: [], items: [] },
  })) writeFileSync(path.join(data, name), JSON.stringify(value));
  const executable = process.env.BILIKARA_TEST_NATIVE_PACKAGE || process.env.BILIKARA_TEST_NATIVE_HOST_BINARY ||
    await buildNativeHost();
  prepare(source);
  original = inventory(source);
  host = await RunningHost.start(executable, home,
    ['--headless', '--port', '0', '--data-dir', data, '--static-dir', path.join(root, 'static')],
    isolatedEnvironment(home));
  const folder = added && await addFolder(host, source);
  await scanned(host);
  await host.api('/api/session-users/add', { name: 'Alice' });
  const lookup = async name => {
    const { items } = await search(host, path.parse(name).name);
    assert.equal(items.length, 1, name);
    return items[0].file_id;
  };
  return { host, lookup, folder, source, original, data };
}

async function terminal(host, id) {
  return waitFor(async () => {
    const state = await stateOf(host);
    const item = [state.current_item, ...state.playlist].find(item => item?.id === id);
    return item && ['ready', 'failed'].includes(item.cache_status) && item;
  }, 'local cache did not settle', 30000);
}

function recordPreparation(t, fixture, item, name, started) {
  const readyMs = Math.round(performance.now() - started);
  assert.match(item.item_incarnation_id, /^i-[0-9a-f]{32}-[0-9a-f]{16}$/i);
  assert.match(item.artifact_set_id, /^a-[0-9a-f]{32}-[0-9a-f]{16}$/i);
  const relative = `artifacts/${item.item_incarnation_id}/${item.artifact_set_id}`;
  const directory = path.join(fixture.data, 'cache', relative);
  const files = ['video-p1.mp4', ...item.audio_variants.map(v => `audio-p${v.page}.m4a`)];
  assert.deepEqual(readdirSync(directory).sort(), files.toSorted());
  assert.deepEqual([item.video_media_url, ...item.audio_variants.map(v => v.audio_url)],
    files.map(file => `/media/${relative}/${file}`));
  let outputBytes = 0;
  for (const file of files) {
    const stats = statSync(path.join(directory, file));
    assert.ok(stats.isFile() && stats.size > 0);
    assert.equal(stats.nlink, 1);
    outputBytes += stats.size;
  }
  const inputBytes = statSync(path.join(fixture.source, name)).size;
  t.diagnostic(JSON.stringify({ name, readyMs, inputBytes, outputBytes }));
}

async function next(host) {
  const { playback_generation, queue_version } = await stateOf(host);
  return host.api('/api/player/next', { playback_generation, expected_queue_version: queue_version });
}

async function readCommittedMedia(page, host, url) {
  const [head, complete, part, invalid] = await Promise.all([
    page.request.head(host.base + url, { headers: { Origin: host.base }, maxRedirects: 0 }),
    host.request(url),
    host.request(url, undefined, { Range: 'bytes=3-1026' }),
    host.request(url, undefined, { Range: 'bytes=99999999-' }),
  ]);
  assert.deepEqual([head.status(), complete.status, part.status, invalid.status], [200, 200, 206, 416]);
  assert.equal(head.headers()['accept-ranges'], 'bytes');
  assert.equal(Number(head.headers()['content-length']), complete.body.length);
  assert.equal((await head.body()).length, 0);
  assert.equal(part.headers['content-range'], 'bytes 3-1026/' + complete.body.length);
  assert.deepEqual(part.body, complete.body.subarray(3, 1027));
}

async function playing(page, id, variant, from = 0) {
  const args = { id, variant, from };
  try {
    await page.waitForFunction(({ id, variant, from }) => {
      const item = state.data?.current_item;
      const { video, audio } = state.hostPlaybackSession || {};
      return item?.id === id && item.selected_audio_variant_id === variant &&
        video && audio && !video.paused && !audio.paused && video.currentTime > from && audio.currentTime > from &&
        video.currentSrc.includes(item.video_media_url) &&
        audio.currentSrc.includes(item.audio_variants.find(v => v.id === variant)?.audio_url);
    }, args, { timeout: 16000 });
  } catch (error) {
    const details = await page.evaluate(() => ({
      phase: state.hostPlaybackSession?.phase,
      status: state.data?.current_item?.cache_status,
      selected: state.data?.current_item?.selected_audio_variant_id,
      media: [...document.querySelectorAll('audio,video')].map(m => [m.tagName, m.readyState, m.paused, m.currentTime, m.error?.code]),
    }));
    assert.fail(error.message + ' ' + JSON.stringify(details));
  }
  const sample = () => page.evaluate(() => {
    const { video: v, audio: a } = state.hostPlaybackSession;
    return [v.currentTime, a.currentTime, v.getVideoPlaybackQuality().totalVideoFrames];
  });
  const before = await sample();
  await page.waitForTimeout(440);
  const after = await sample();
  assert.ok(after[0] > before[0] + .1 && after[1] > before[1] + .1 && after[2] > before[2],
    JSON.stringify({ id, variant, before, after }));
  return after;
}

async function openHost(browser, host) {
  const context = await browser.newContext();
  await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
  await context.route('**/*', route =>
    new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  return context.newPage();
}

// The song is prepared and stays so. What is missing is this device's decoder,
// so nothing is downloaded, prepared or tried again until somebody asks.
async function refusedInPlace(t, page, host, lookup, id) {
  const panel = page.locator('.local-playback-rejected');
  await panel.waitFor({ state: 'visible' });
  const requests = [];
  page.on('request', request => requests.push(new URL(request.url()).pathname));
  const before = (await stateOf(host)).current_item;
  for (const [language, text] of [['en', /can.t play/i], ['ja', /再生/], ['zh', /这台设备放不了/]]) {
    await page.evaluate(language => setLanguage(language), language);
    await page.waitForFunction(({ source, flags }) => new RegExp(source, flags).test(
      document.querySelector('.local-playback-rejected p').textContent), { source: text.source, flags: text.flags });
    if (process.env.BILIKARA_TEST_SCREENSHOTS) {
      await page.locator('#player-frame').screenshot({ path: path.join(process.env.BILIKARA_TEST_SCREENSHOTS, `rejected-${language}.png`) });
    }
  }
  await page.waitForTimeout(3000);
  assert.ok(await panel.isVisible());
  assert.equal(await page.locator('.split-playback-start-button:visible').count(), 0);
  assert.deepEqual(requests.filter(route => /^\/(?:media|api\/cache)\//.test(route)), []);
  const after = (await stateOf(host)).current_item;
  assert.deepEqual([after.id, after.cache_status, after.artifact_set_id], [id, 'ready', before.artifact_set_id]);
  const [prepare, next] = await panel.locator('button').all();
  await prepare.click();
  await waitFor(async () => {
    const { current_item } = await stateOf(host);
    return current_item.cache_status === 'ready' && current_item.artifact_set_id !== before.artifact_set_id;
  }, 'the song is prepared again', 30000);
  await panel.waitFor({ state: 'visible' });
  const following = await add(host, await lookup(phoneVideo.name), { allow_repeat: true });
  await page.waitForFunction(id => state.data?.playlist?.[0]?.id === id, following.item_id);
  await next.click();
  await page.waitForFunction(id => state.data?.current_item?.id === id, following.item_id);
}

test('hvc1 portrait MOV is prepared even when this renderer cannot decode it', {
  timeout: 75000, skip: !(process.env.BILIKARA_TEST_LIBAV_COMPANION || process.env.BILIKARA_TEST_NATIVE_PACKAGE),
}, async t => {
  const sample = await fixture(t, root => generate(root, phoneVideo, 4));
  const { host, lookup } = sample;
  const browser = await chromium.launch({ headless: true, args: ['--autoplay-policy=no-user-gesture-required'] });
  try {
    const page = await openHost(browser, host);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(host.base);
    const file = await lookup(phoneVideo.name);
    // The real report of this page and the real scan of this file meet in the answer.
    await page.waitForFunction(() => state.localPictureReportKey === 'legacy' && state.mediaCapabilitiesSignature?.includes('unplayable_pictures'));
    const refuses = await page.evaluate(() => unplayableLocalPictures().includes('hevc'));
    const [row] = (await search(host, phoneVideo.name.replace(/\.\w+$/, ''))).items;
    t.diagnostic('hvc1 hint ' + JSON.stringify({ refuses, hint: row.hint }));
    assert.deepEqual([row.file_id, row.supported, row.hint], [file, true, refuses ? 'device' : undefined]);
    const started = performance.now();
    const { item_id } = await add(host, file);
    const prepared = await terminal(host, item_id);
    assert.equal(prepared.cache_status, 'ready', prepared.cache_message);
    assert.deepEqual(prepared.audio_variants.map(v => v.id), ['p1_track_1']);
    recordPreparation(t, sample, prepared, phoneVideo.name, started);
    const outcome = await page.waitForFunction(id => {
      const video = state.hostPlaybackSession?.video;
      if (!video || video.dataset.playerItemId !== id) return;
      if (video.error) {
        if (elements.appToast.textContent === t('localVideo.reason.unsupported_codec')
          && !elements.appToast.classList.contains('hidden')) return { code: video.error.code };
      } else if (video.currentTime > .2 && video.getVideoPlaybackQuality().totalVideoFrames > 0) {
        return { frames: true };
      }
    }, item_id, { timeout: 12000 });
    const observed = await outcome.jsonValue();
    assert.ok(observed.frames || [3, 4].includes(observed.code));
    t.diagnostic('hvc1 renderer ' + JSON.stringify(observed));
    if (observed.code) await refusedInPlace(t, page, host, lookup, item_id);
    if (!observed.code) {
      const live = (await stateOf(host)).current_item;
      assert.equal(live.cache_status, 'ready');
      assert.equal(live.artifact_set_id, prepared.artifact_set_id);
    }
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test('desktop Host splits the registered input and Chromium plays and switches each committed group', {
  timeout: 210000, skip: !(process.env.BILIKARA_TEST_LIBAV_COMPANION || process.env.BILIKARA_TEST_NATIVE_PACKAGE),
}, async t => {
  const samples = await fixture(t, generateAll);
  const { host, lookup, source, original, folder } = samples;
  assert.equal((await stateOf(host)).capabilities.local_videos, 1);
  assert.equal((await stateOf(host)).capabilities.local_video_sources, true);
  const remote = new HttpClient(host.base);
  await remote.request('/remote');
  await remote.api('/api/remote-identity/register', { name: 'Guest' });
  const first = await lookup(cases[0].name);
  assert.equal((await stateOf(remote)).capabilities.local_videos, 1);
  assert.equal((await stateOf(remote)).capabilities.local_video_sources, undefined);
  await assert.rejects(add(remote, first, {url:'invalid'}), expectError('invalid_request', 400));
  await share(host, false);
  await assert.rejects(add(remote, first, { requester_name: undefined }), expectError('not_found', 404));
  assert.equal((await stateOf(remote)).capabilities.local_videos, undefined);
  assert.equal((await stateOf(host)).capabilities.local_videos, 1);
  await share(host, true);
  await assert.rejects(add(host, first, { path: source }), expectError('invalid_request', 400));
  const browser = await chromium.launch({ headless: true, args: ['--autoplay-policy=no-user-gesture-required'] });
  try {
    const page = await openHost(browser, host), errors = [], media = new Set();
    page.on('pageerror', error => errors.push(error.message));
    page.on('response', res => {
      if (res.ok() && new URL(res.url()).pathname.startsWith('/media/')) media.add(new URL(res.url()).pathname);
    });
    await page.goto(host.base);
    page.setDefaultTimeout(12000);
    for (const [index, { name, pages, pictureDelay, soundDelay }] of cases.entries()) {
      const file = await lookup(name);
      const started = performance.now();
      const { item_id } = await add(host, file, { position: index ? 'next' : 'tail' });
      if (!index) await assert.rejects(add(host, file), expectError('duplicate_session_request', 409));
      if (index === 1) {
        await page.locator('#work-rail-queue').click();
        await page.waitForFunction(id => state.data?.playlist?.[0]?.id === id, item_id);
        await page.locator('#next-button').click();
        await page.waitForFunction(id => state.data?.current_item?.id === id, item_id);
      } else if (index) await next(host);
      const item = await terminal(host, item_id);
      assert.equal(item.cache_status, 'ready', name + ' ' + item.cache_message);
      assert.equal(item.requester_name, 'Alice');
      assert.deepEqual(item.audio_variants.map(v => v.id), pages.map(n => 'p' + n + '_track_' + n));
      recordPreparation(t, samples, item, name, started);
      assert.ok(!JSON.stringify(item.cache_download_tracks).includes('ROOT_PRIVATE_CACHE'));
      assert.equal((await stateOf(host)).current_item.id, item_id);
      if (!index) {
        await Promise.all([item.video_media_url, item.audio_variants[0].audio_url]
          .map(url => readCommittedMedia(page, host, url)));
        const ids = { item_id, expected_item_incarnation_id: item.item_incarnation_id };
        await assert.rejects(host.api('/api/cache/audio', { ...ids, page: 1 }), expectError('invalid_request', 400));
        await assert.rejects(host.api('/api/cache/audio', { ...ids, page: 7 }), expectError('invalid_request', 400));
        const retry = options => host.api('/api/cache/retry', { ...ids, force: true, ...options });
        await assert.rejects(retry({ force: false }), expectError('retry_not_allowed', 409));
        await assert.rejects(retry({ expected_item_incarnation_id: 'old' }), expectError('stale_item', 409));
        await assert.rejects(retry({ file_id: file }), expectError('invalid_request', 400));
        await assert.rejects(retry({ page: 1 }), expectError('invalid_request', 400));
        assert.equal((await stateOf(host)).current_item.artifact_set_id, item.artifact_set_id);
      }
      const variants = [...item.audio_variants].sort((a, b) =>
        Number(b.id === item.selected_audio_variant_id) - Number(a.id === item.selected_audio_variant_id));
      for (const [i, variant] of variants.entries()) {
        if (i) await page.locator(`.audio-variant-button[data-variant-id="${variant.id}"]:visible`).click();
        // The aligned video deliberately displays the first frame through
        // the original picture delay. Measure movement after that interval.
        const clocks = await playing(page, item.id, variant.id, Number(pictureDelay || soundDelay || 0));
        assert.ok(media.has(item.video_media_url) && media.has(variant.audio_url));
        t.diagnostic(name + ' ' + variant.id + ' clocks and frames ' + JSON.stringify(clocks));
      }
      assert.deepEqual(inventory(source), original);
    }
    const broken = await lookup('broken.mp4');
    const invalid = ['damaged', 'unsupported_format', 'read_failed'];
    // A completed background probe can reject the request before admission.
    // Otherwise the first cache probe must fail only this queue entry.
    const result = await add(host, broken).catch(error => {
      assert.ok(expectError('unsupported', 422)(error), String(error.data?.code));
      return null;
    });
    if (result) {
      const failure = await terminal(host, result.item_id);
      assert.equal(failure.cache_status, 'failed');
      assert.equal(failure.cache_message, '');
      assert.ok(invalid.includes(failure.local_video.detail));
      assert.equal(failure.video_media_url, '');
      assert.deepEqual(failure.audio_variants, []);
    } else {
      const { items } = await search(host, 'broken');
      assert.notEqual(items[0].supported, true);
      assert.deepEqual((await stateOf(host)).playlist, []);
    }
    const requested = { requester_name: undefined, position: 'next' };
    await assert.rejects(add(remote, first, requested), expectError('duplicate_session_request', 409));
    const repeat = await add(remote, first, { ...requested, allow_repeat: true });
    const replay = await terminal(host, repeat.item_id);
    assert.equal(replay.cache_status, 'ready');
    assert.equal(replay.requester_name, 'Guest');
    assert.equal((await remote.request(replay.video_media_url)).status, 403);
    assert.equal((await remote.request(replay.audio_variants[0].audio_url)).status, 403);
    assert.equal((await stateOf(host)).playlist[0].id, repeat.item_id);
    const old = (await stateOf(host)).current_item;
    await removeFolder(host, folder);
    await page.waitForTimeout(4350);
    const live = (await stateOf(host)).current_item;
    assert.equal(live.artifact_set_id, old.artifact_set_id);
    assert.equal(live.cache_status, 'ready');
    await next(host);
    await playing(page, repeat.item_id, replay.audio_variants[0].id);
    assert.equal((await stateOf(host)).current_item.artifact_set_id, replay.artifact_set_id);
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

test('the Host page adds a folder, and both pages find, request and play its songs', {
  timeout: 120000, skip: !(process.env.BILIKARA_TEST_LIBAV_COMPANION || process.env.BILIKARA_TEST_NATIVE_PACKAGE),
}, async t => {
  // One name tells the artist, the other one does not.
  const names = ['林 - dual.mkv', 'single.mp4'], titles = names.map(name => path.parse(name).name);
  const { host, source } = await fixture(t, directory => {
    for (const name of names) {
      const made = name.split(' - ').at(-1);
      generate(directory, cases.find(item => item.name === made));
      if (made !== name) renameSync(path.join(directory, made), path.join(directory, name));
      writeFileSync(path.join(directory, path.parse(name).name + '.png'), coverPng(name.length * 32, 180));
    }
  }, false);
  const browser = await chromium.launch({ headless: true, args: ['--autoplay-policy=no-user-gesture-required'] });
  try {
    const page = await openHost(browser, host), errors = [];
    page.setDefaultTimeout(12000);
    page.on('pageerror', error => errors.push(error.message));
    // Only the system's own dialog is missing. Its choice is offered to the real library.
    await page.exposeFunction('chooseFixture', async kind =>
      offer(host, kind, kind === 'folder' ? source : path.join(source, names[1])));
    await page.addInitScript(() => {
      window.BilikaraLocalVideoPicker = { pick: kind => window.chooseFixture(kind) };
    });
    await page.goto(host.base);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
    await page.evaluate(() => {
      activateHostWorkspace('request');
      activateRequestSubview('search');
      activateSearchMode('local');
      document.querySelector('#requester-select').value = 'Alice';
    });
    const card = '.local-video-frame:not([hidden]) .local-video-card', dialog = '#local-video-dialog[open]';
    await page.locator(card).first().click();
    await page.click('.local-video-path .settings-tool-button');
    await page.click('#local-video-add-folder');
    await page.locator('.local-video-folder').waitFor();
    assert.equal((await folders(host)).folders.length, 1);
    await scanned(host);
    await page.keyboard.press('Escape');
    await page.waitForSelector(dialog, { state: 'hidden' });
    const find = async (page, name) => {
      await page.locator(card).first().waitFor();
      await page.fill('#search-query', name);
      await page.press('#search-query', 'Enter');
      const found = page.locator(card).filter({ hasText: name });
      await found.waitFor();
      await found.click();
      await page.waitForSelector('.local-video-facts');
      await page.click('.song-detail-view:not(.hidden) [data-song-detail-request]');
      await page.waitForSelector('.local-video-facts', { state: 'detached' });
    };
    await find(page, 'dual');
    const first = await waitFor(async () => (await stateOf(host)).current_item, 'the song did not join the queue');
    assert.equal(first.display_title, titles[0]);
    assert.equal(first.requester_name, 'Alice');
    const ready = await terminal(host, first.id);
    assert.equal(ready.cache_status, 'ready', ready.cache_message);
    await playing(page, first.id, 'p1_track_1');
    // The picture comes from the real snapshot and the real endpoint.
    const shown = (page, selector, not = '') => page.waitForFunction(({ selector, not }) => {
      const image = document.querySelector(selector);
      return image && !image.hidden && image.complete && image.naturalWidth > 0 && image.src !== not
        && new URL(image.src).pathname.startsWith('/api/local-videos/covers/') && image.src;
    }, { selector, not }).then(handle => handle.jsonValue());
    await page.evaluate(() => { applyPlaybackAmbience(true); activateHostWorkspace('queue'); });
    const artwork = await shown(page, '.queue-current-cover img');
    assert.equal(artwork, host.base + '/api/local-videos/covers/' + (await stateOf(host)).current_item.local_video.cover);

    const context = await browser.newContext();
    await context.request.get(host.base + '/remote');
    const named = await context.request.post(host.base + '/api/remote-identity/register', { data: { name: 'Guest' } });
    assert.equal(named.status(), 200);
    const remote = await context.newPage();
    remote.setDefaultTimeout(12000);
    remote.on('pageerror', error => errors.push(error.message));
    await remote.goto(host.base + '/remote');
    await remote.waitForFunction(() => state.data?.capabilities?.local_videos === 1);
    // The question for a name fades out once the page knows that this device has one.
    await remote.locator('#remote-identity-modal').waitFor({ state: 'hidden' });
    await remote.evaluate(() => { activateRemoteRequestView('search'); activateRemoteSearchMode('local'); });
    await find(remote, 'single');
    const second = await waitFor(async () => (await stateOf(host)).playlist[0], 'the request of the Remote did not arrive');
    assert.equal(second.display_title, 'single');
    assert.equal(second.requester_name, 'Guest');
    assert.equal((await terminal(host, second.id)).cache_status, 'ready');
    assert.equal(await shown(remote, '#playback-dock-cover-image'), artwork);
    const waiting = await shown(page, '#playlist .song-cover img');
    assert.notEqual(waiting, artwork);
    // Another screen has no right to the endpoint, so it never gets the address.
    assert.deepEqual(await page.evaluate(() => [true, false].map(host =>
      presentationSongState(state.data.playlist[0], host).cover)), [waiting, '']);
    await next(host);
    await playing(page, second.id, 'p1_track_1');
    assert.equal(await shown(page, '.queue-current-cover img', artwork), waiting);
    assert.equal(await shown(remote, '#playback-dock-cover-image', artwork), waiting);
    // Without sharing the phone keeps the title and loses the picture.
    await share(host, false);
    await remote.waitForFunction(() => state.data.current_item && !state.data.current_item.local_video?.cover
      && !document.querySelector('#playback-dock-cover-image').hasAttribute('src'));
    const { data: closed } = await (await context.request.get(host.base + '/api/state')).json();
    assert.equal(closed.current_item.display_title, 'single');
    assert.equal(JSON.stringify(closed).includes('"cover":'), false);
    assert.equal((await context.request.get(waiting)).ok(), false);
    assert.equal(await shown(page, '.queue-current-cover img'), waiting);

    // Both songs were played. Every export and its preview name them by the whole file name, once.
    await share(host, true);
    await next(host);
    for (const [client, view] of [[page.context(), page], [context, remote]]) {
      await view.waitForFunction(() => state.data.history?.length === 2);
      const preview = await view.evaluate(() => [BilikaraExportDownload.exportPreviewModel(state.data, 'history'), t('localVideo.tab')]);
      assert.deepEqual(preview[0], { count: 2, titles: titles.map(title => `${title}（${preview[1]}）`) });
      const csv = await client.request.get(host.base + '/api/playlist/export?format=csv&source=history');
      assert.deepEqual(csvRows(await csv.body()).slice(1).map(row => row[1]), titles);
      const image = await client.request.get(host.base + '/api/history/export?format=image&source=history');
      assert.equal(image.headers()['content-type'], 'image/png');
    }
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});

let runtime;
const cacheTests = () => runtime ??= buildNativeHostTests();

test('the native cache accepts only complete, verified groups and retires cancelled attempts', {
  timeout: 480000, skip: !process.env.BILIKARA_TEST_LIBAV_COMPANION,
}, async t => {
  const home = mkdtempSync(path.join(realpathSync.native(tmpdir()), 'local-split-'));
  removeAfterHosts(t, home);
  const media = path.join(home, 'fixtures');
  mkdirSync(media);
  generateAll(media);
  generateLocalOnly(media);
  const env = {
    ...isolatedEnvironment(home), TEMP: home, TMP: home, TMPDIR: home,
    BILIKARA_TEST_LOCAL_VIDEO_FIXTURES: media,
    BILIKARA_TEST_LIBAV_COMPANION: process.env.BILIKARA_TEST_LIBAV_COMPANION,
    BILIKARA_TEST_LOUDNESS_OUT: path.join(home, 'loudness'),
  };
  mkdirSync(env.BILIKARA_TEST_LOUDNESS_OUT);
  const result = await runNative(await cacheTests(), [
    'native_host::cache::log_tests::local_split::', '--include-ignored',
    '--skip', 'loopback_comparison_host', '--skip', 'mixed_playback_host', '--test-threads=1',
  ], env, 120000, home);
  assert.equal(result.status, 0, result.stdout + result.stderr);
  // Windows also exercises cancellation before and during cleanup, and denied deletion.
  const expected = process.platform === 'win32' ? 40 : 37;
  assert.ok(result.stdout.includes(`test result: ok. ${expected} passed; 0 failed; 0 ignored`), result.stdout);
  t.diagnostic(result.stdout.trim());
  // Automatic volume must find what an independent meter finds in every track,
  // lossless and downmixed ones too, or such songs stand out from the others.
  const report = JSON.parse(readFileSync(path.join(env.BILIKARA_TEST_LOUDNESS_OUT, 'report.json'), 'utf8'));
  assert.equal(report.length, 10);
  for (const { file, measured } of report) {
    const meter = spawnSync('ffmpeg', ['-nostdin', '-hide_banner', '-i', path.join(env.BILIKARA_TEST_LOUDNESS_OUT, file),
      '-af', 'ebur128', '-f', 'null', '-'], { encoding: 'utf8', windowsHide: true, timeout: 30000 });
    const expected = Number(/Summary:[\s\S]*?I:\s+(-[\d.]+) LUFS/.exec(meter.stderr)?.[1]);
    t.diagnostic(JSON.stringify({ file, expected, measured }));
    for (const fact of Object.values(measured)) {
      assert.ok(Math.abs(fact.integrated_lufs - expected) < .3, file);
    }
  }
});

// A separate streaming writer on the same volume as the source and cache.
// Keep its working file bounded to 4 MiB. Flush every block so buffered
// writes cannot absorb the entire trial without competing with the reader.
async function recordOnVolume(home, signal) {
  const file = await open(path.join(home, 'recording.bin'), 'wx');
  try {
    const block = Buffer.alloc(65536, 0x5a);
    let writes = 0, first, last;
    while (!signal.aborted) {
      block.writeUInt32LE(writes);
      const { bytesWritten } = await file.write(block, 0, block.length, (writes % 64) * block.length);
      assert.equal(bytesWritten, block.length);
      await file.datasync();
      writes++;
      last = performance.now();
      first ??= last;
      await delay(10);
    }
    return { writes, bytes: writes * block.length, spanMs: Math.round(last - first) };
  } finally {
    await file.close();
  }
}

// Test-only Rust provider, isolated in a fresh process per trial. Never
// enable artificial delays, provider overrides or signal files in the Host.
async function compare(t, browser, mixed, busy) {
  const home = mkdtempSync(path.join(realpathSync.native(tmpdir()), 'cache-comparison-'));
  removeAfterHosts(t, home);
  const network = path.join(home, 'network'), source = path.join(home, 'source');
  mkdirSync(network);
  mkdirSync(source);
  generate(network, cases[0], 30);
  const split = spawnSync('ffmpeg', ['-nostdin', '-loglevel', 'error', '-n', '-i', path.join(network, 'single.mp4'),
    '-map', '0:v', '-c', 'copy', path.join(network, 'video.mp4'),
    '-map', '0:a', '-c', 'copy', path.join(network, 'audio.m4a')],
  { windowsHide: true, encoding: 'utf8', timeout: 30000 });
  assert.equal(split.status, 0, split.stderr);
  if (mixed) generate(source, cases.find(c => c.channels === 6), 30);
  const child = spawn(await cacheTests(),
    ['--ignored', '--exact', 'native_host::cache::log_tests::local_split::loopback_comparison_host', '--nocapture'], {
      windowsHide: true, cwd: home, env: {
        ...isolatedEnvironment(home), BILIKARA_HOST: '127.0.0.1', BILIKARA_PORT: '0',
        BILIKARA_TEST_LOCAL_COMPARISON_DIR: home,
        BILIKARA_TEST_LOCAL_PRIORITY: process.env.BILIKARA_TEST_LOCAL_PRIORITY || 'normal',
        BILIKARA_TEST_LIBAV_COMPANION: process.env.BILIKARA_TEST_LIBAV_COMPANION,
      },
    });
  const done = new Promise((resolve, reject) => {
    child.on('error', reject);
    child.on('close', resolve);
  });
  let stdout = '', stderr = '';
  child.stdout.on('data', bytes => { stdout += bytes; });
  child.stderr.on('data', bytes => { stderr += bytes; });
  const context = await browser.newContext();
  const controller = new AbortController();
  let writer;
  try {
    const bootstrap = path.join(home, 'bootstrap');
    await waitFor(() => {
      assert.equal(child.exitCode, null, stderr || stdout);
      return existsSync(bootstrap);
    }, 'comparison Host startup', 30000);
    const url = readFileSync(bootstrap, 'utf8');
    const host = new HttpClient(new URL(url).origin);
    assert.equal((await host.request(url)).status, 200);
    await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
    await context.route('**/*', route =>
      new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
    let localId;
    if (mixed) {
      await addFolder(host, source);
      await scanned(host);
      localId = (await search(host)).items[0].file_id;
    }
    const page = await context.newPage();
    await page.goto(host.base);
    const current = await terminal(host, 'network-current');
    assert.equal(current.cache_status, 'ready');
    await playing(page, current.id, 'p1_track_1');
    await page.waitForFunction(() => {
      const { video, audio } = state.hostPlaybackSession;
      return [video, audio].every(m => m.currentTime >= 2 && !m.paused && !m.seeking && m.readyState >= 3);
    });
    await page.evaluate(() => {
      const { video, audio } = state.hostPlaybackSession;
      const log = { video, audio, samples: [], waits: 0, stalls: 0, seeks: 0, events: [], before: video.getVideoPlaybackQuality().droppedVideoFrames };
      window.cacheComparison = log;
      for (const element of [video, audio]) {
        element.addEventListener('waiting', () => {
          log.waits++;
          log.events.push([element.tagName, element.currentTime, element.seeking, element.readyState,
            element.buffered.length ? element.buffered.end(element.buffered.length - 1) : 0]);
        });
        element.addEventListener('seeking', () => log.seeks++);
        element.addEventListener('stalled', () => log.stalls++);
      }
      const sample = () => log.samples.push([performance.now(), video.currentTime, audio.currentTime]);
      sample();
      log.timer = setInterval(sample, 50);
    });
    if (busy) writer = recordOnVolume(home, controller.signal).catch(error => ({ error }));
    const start = performance.now();
    const local = mixed && (await add(host, localId)).item_id;
    child.stdin.write('download\n');
    const bytes = [], range = [], localState = [];
    let networkReady = null, localReady = null;
    do {
      const snapshot = await stateOf(host);
      if (mixed) assert.equal(snapshot.playlist[0]?.id, local);
      const networkItem = snapshot.playlist.find(i => i.id === 'network-next');
      const localItem = snapshot.playlist.find(i => i.id === local);
      const elapsed = Math.round(performance.now() - start);
      if (networkItem?.cache_status === 'ready') networkReady ??= elapsed;
      if (localItem?.cache_status === 'ready') localReady ??= elapsed;
      if (localItem && localItem.cache_status !== localState.at(-1)?.[1]) {
        localState.push([elapsed, localItem.cache_status]);
      }
      if (networkItem?.cache_download_current_bytes > 0) bytes.push(networkItem.cache_download_current_bytes);
      const from = performance.now();
      const res = await host.request(current.video_media_url, undefined, { Range: 'bytes=0-65535' });
      assert.equal(res.status, 206);
      assert.equal(res.body.length, 65536);
      range.push(Math.round(performance.now() - from));
      await delay(90);
    } while (performance.now() - start < 6300);
    controller.abort();
    const stats = await page.evaluate(() => {
      const log = window.cacheComparison;
      clearInterval(log.timer);
      const { video, audio } = state.hostPlaybackSession;
      const { samples, waits, stalls } = log;
      const gap = [1, 2].map(n => {
        let last = samples[0], max = 0;
        for (const sample of samples.slice(1)) {
          if (sample[n] > last[n]) {
            max = Math.max(max, sample[0] - last[0]);
            last = sample;
          }
        }
        return Math.round(Math.max(max, samples.at(-1)[0] - last[0]));
      });
      return { retained: log.video === video && log.audio === audio,
        waits, stalls, seeks: log.seeks, events: log.events, maxClockGapMs: gap,
        dropped: video.getVideoPlaybackQuality().droppedVideoFrames - log.before,
        elapsedMs: Math.round(samples.at(-1)[0] - samples[0][0]),
        advancedMs: [1, 2].map(n => Math.round((samples.at(-1)[n] - samples[0][n]) * 1000)),
        driftMs: Math.round(Math.max(...samples.map(([,v,a]) => Math.abs(v - a))) * 1000) };
    });
    const recording = await writer;
    if (recording?.error) throw recording.error;
    const priority = stderr.match(/comparison-priority (\w+) (-?\d+) (-?\d+)/)?.slice(1);
    range.sort((a,b) => a - b);
    const report = { mixed, busy, recording, priority, ...stats,
      rangeRequests: range.length, rangeP95Ms: range[Math.floor(range.length * .95)],
      networkReady, localReady, localState, networkAdvances: new Set(bytes).size };
    t.diagnostic(JSON.stringify(report));
    if (busy) assert.ok(recording.writes >= 32 && recording.spanMs >= 5000);
    assert.ok(stats.retained, 'preparation kept both playing media elements');
    assert.equal(stats.waits + stats.stalls, 0);
    assert.equal(stats.dropped, 0);
    assert.ok(stats.advancedMs.every(ms => ms > stats.elapsedMs - 350));
    assert.ok(stats.maxClockGapMs.every(ms => ms < 500));
    assert.ok(report.networkAdvances > 5 && networkReady !== null);
    assert.ok(bytes.every((b,i) => !i || b >= bytes[i-1]));
    if (mixed) {
      if (process.platform === 'win32') assert.ok(priority, stderr);
      assert.ok(localState.some(([, status]) => status === 'downloading'));
      assert.ok(localReady >= 2700);
    }
    return report;
  } finally {
    controller.abort();
    await writer;
    await context.close();
    if (child.exitCode === null) child.stdin.end('stop\n');
    const timer = setTimeout(() => child.kill(), 15000);
    try { assert.equal(await done, 0, stderr || stdout); }
    finally { clearTimeout(timer); }
  }
}

for (const busy of [false, true]) {
  const load = busy ? 'a busy volume and a slow local read' : 'a slow local read';
  test(`${load} beside a network download leaves playback clocks and Range responses running`, {
    timeout: 180000, skip: !process.env.BILIKARA_TEST_LIBAV_COMPANION,
  }, async t => {
    const browser = await chromium.launch({ headless: true, args: ['--autoplay-policy=no-user-gesture-required'] });
    try {
      const baseline = await compare(t, browser, false, busy);
      const mixed = await compare(t, browser, true, busy);
      assert.ok(mixed.networkReady <= baseline.networkReady + 1200);
    } finally {
      await browser.close();
    }
  });
}
