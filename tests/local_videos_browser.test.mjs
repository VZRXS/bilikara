// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {chromium, webkit} from 'playwright';

const fixture = name => JSON.parse(readFileSync(new URL('./fixtures/local_videos/' + name + '.json', import.meta.url), 'utf8'));
const read = file => readFileSync(new URL('../static/' + file, import.meta.url));
const messages = JSON.parse(read('i18n.json')).languages;
const prefix = '/api/local-videos/';
const current = '.local-video-frame:not([hidden])';
const card = current + ' .local-video-card';
const dialog = '#local-video-dialog[open]';
const file = {name:'Test.mkv', mimeType:'video/x-matroska', buffer:Buffer.from('123456789')};

async function open(browser, {remote = false, enabled = true, internet = false, transfers = true, width = remote ? 360 : 1280, height = 850, platform} = {}) {
  const page = await browser.newPage({viewport:{width, height}, reducedMotion:'reduce', locale:'zh-CN'});
  const errors = [], calls = [], snapshot = fixture('snapshot').data;
  page.on('pageerror', error => errors.push(error.message));
  const catalog = fixture('search').data, devices = fixture('devices').data;
  const folders = fixture('folders').data;
  catalog.items[0].hint = 'cast';
  if (remote) {
    devices.devices[0].own = false;
    devices.devices.unshift({id:'self', kind:'tablet', name:'Alice', own:true, host:false, count:0});
    for (const item of catalog.items) {
      item.device.own = false;
      delete item.folder;
      delete item.duration;
      delete item.audio_tracks;
    }
  }
  if (!transfers) delete snapshot.capabilities.local_video_transfers;
  if (!enabled || internet) {
    delete snapshot.local_videos;
    Object.assign(snapshot, fixture('public').data, {history:[]});
  }
  const mock = {fail:false, refuse:false, page, calls, errors, snapshot, catalog, folders};
  await page.addInitScript(({remote}) => {
    window.EventSource = class extends EventTarget {
      constructor() { super(); window.stream = this; }
      close() {}
    };
    if (!remote) window.BilikaraLocalVideoPicker = {pick:async kind => kind === 'file'
      ? {name:'Private.mkv', grant:'file-grant', size:2147483648} : {name:'New', grant:'folder-grant'}};
  }, {remote});
  await page.route('**/*', async route => {
    const request = route.request(), url = new URL(request.url()), path = url.pathname;
    if (url.origin !== 'http://localhost') return route.abort();
    if (!path.startsWith('/api/')) {
      const asset = path === '/' ? 'index.html' : path === '/remote' ? 'remote.html' : path.slice(1);
      const types = {html:'text/html', js:'text/javascript', css:'text/css', json:'application/json', svg:'image/svg+xml'};
      if (platform && path === '/') return route.fulfill({contentType:types.html,
        body:read(asset).toString().replace('<html ', `<html data-native-host="true" data-host-platform="${platform}" `)});
      if (internet && asset === 'remote-transport-client.js') return route.fulfill({
        contentType:types.js, body:'window.BilikaraRemoteTransport = {mode:"internet", ready:async()=>{}};',
      });
      try { return await route.fulfill({contentType:types[asset.split('.').pop()], body:read(asset)}); }
      catch { return route.fulfill({status:404, body:''}); }
    }
    const block = path === prefix + 'block';
    const body = block ? request.postDataBuffer() : request.postData() ? request.postDataJSON() : null;
    const params = Object.fromEntries(url.searchParams);
    const ok = data => route.fulfill({json:{ok:true, data}});
    calls.push({path, params, body, headers:request.headers()});
    if (path === '/api/player/claim-program') return ok({claimed:true});
    if (path === '/api/remote-identity') return ok({registered:true, name:'Alice', user_id:'alice', session_id:'room1'});
    if (path === '/api/gatcha/search') return ok({items:[], matched_count:0, has_more:false});
    if (path === '/api/playlist/add' || path === '/api/cache/retry') {
      snapshot.state_revision++;
      snapshot.revision++;
      if (path.endsWith('/add')) snapshot.playlist.push({...snapshot.playlist[0], id:'new'+snapshot.revision,
        item_incarnation_id:'added'+snapshot.revision, display_title:'Test'});
      return ok(snapshot);
    }
    if (path === prefix + 'covers/cover1') return route.fulfill({contentType:'image/svg+xml',
      body:'<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"/>'});
    if (!path.startsWith(prefix)) return ok(snapshot);
    if (block && mock.refuse) return route.fulfill({status:409, json:fixture('refused')});
    switch (path.slice(prefix.length)) {
      case 'devices': return ok(devices);
      case 'search': {
        if (mock.fail) return route.fulfill({status:409, json:{ok:false, code:'library_changed', error:'library_changed'}});
        const offset = Number(params.offset), limit = Number(params.limit);
        const items = catalog.items.filter(item => (!params.device_id || item.device.id === params.device_id)
          && (!params.q || item.title.includes(params.q)));
        if (mock.splitRevision && params.q === '-') {
          mock.splitRevision -= 1;
          return ok({...catalog, revision:100 + mock.splitRevision, offset, limit, matched_count:items.length,
            has_more:true, next_offset:offset + 1, items:items.slice(offset, offset + 1)});
        }
        const more = offset + limit < items.length;
        return ok({...catalog, offset, limit, matched_count:items.length, has_more:more,
          next_offset:more ? offset+limit : null, items:items.slice(offset, offset+limit)});
      }
      case 'folders': return ok(folders);
      case 'settings':
      case 'add':
      case 'update':
      case 'remove':
        if (body.expected_revision !== folders.revision) return route.fulfill({status:409, json:{ok:false, code:'library_changed'}});
        folders.revision++;
        if (body.grant) folders.folders.push({id:'extra', name:'New', count:1, unsupported:0, state:'ready'});
        if (body.folder_id) folders.folders = folders.folders.filter(item => item.id !== body.folder_id);
        for (const key of ['sharing', 'accept_transfers']) if (key in body) folders[key] = body[key];
        break;
      case 'register': return remote ? ok({file_id:body.file_id, device_id:'self'}) : route.fulfill({json:fixture('register')});
    }
    return route.fulfill({json:fixture('ack')});
  });
  await page.goto('http://localhost/' + (remote ? 'remote' : ''));
  await page.waitForFunction(remote => typeof state !== 'undefined' && state.data
    && (remote ? state.eventSource : state.hasValidStateResponse && !state.hostPlaybackBootstrapRestartPending), remote);
  await page.evaluate(remote => {
    if (remote) state.eventSource.dispatchEvent(new MessageEvent('state', {data:JSON.stringify(state.data)}));
    else activateHostWorkspace('request');
    setLanguage('zh');
  }, remote);
  mock.navigate = view => page.evaluate(({remote, view}) => {
    if (remote) {
      activateRemoteRequestView(view);
      if (view === 'search') activateRemoteSearchMode('local');
    } else {
      activateRequestSubview(view);
      if (view === 'search') activateSearchMode('local');
      if (document.querySelector('#requester-select option[value="Alice"]')) document.querySelector('#requester-select').value = 'Alice';
    }
  }, {remote, view});
  mock.event = event => page.evaluate(data => state.eventSource.dispatchEvent(
    new MessageEvent('local_video', {data:JSON.stringify(data)})), event);
  mock.sent = path => calls.filter(call => call.path === path);
  mock.wait = async (path, trigger) => {
    const pending = page.waitForResponse(response => new URL(response.url()).pathname === path);
    await trigger();
    await pending;
    return mock.sent(path).at(-1);
  };
  return mock;
}

async function search(page, query) {
  await page.fill('#search-query', query);
  await page.click('#search-button');
  await page.waitForSelector('#search-button:not([disabled])');
}
async function manage(page) {
  await page.locator(card).first().click();
  await page.click('.local-video-path .settings-tool-button');
  await page.waitForSelector(dialog + ' [role="switch"]', {state:'attached'});
}
async function checkRowEnd(row, labels) {
  const buttons = row.locator('button');
  assert.deepEqual(await buttons.allInnerTexts(), labels);
  const box = await row.boundingBox();
  const rects = await buttons.evaluateAll(nodes => nodes.map(node => {
    const {left, top, right} = node.getBoundingClientRect();
    return {left, top, right};
  }));
  assert.ok(rects[0].left >= box.x - 1);
  assert.ok(Math.abs(rects.at(-1).right - box.x - box.width) <= 1);
  assert.ok(rects.every(rect => Math.abs(rect.top - rects[0].top) <= 1));
}
function requestBody(device_id, file_id, position) {
  return {local_video:{device_id, file_id}, requester_name:'Alice', position, allow_repeat:false};
}

// A new program advances both revisions. A late cover changes only the state revision.
async function update(app, patch) {
  if (patch.playback_program) app.snapshot.revision++;
  Object.assign(app.snapshot, patch);
  app.snapshot.state_revision++;
  const {page, snapshot} = app;
  await page.evaluate(data => {
    if (typeof acceptHostStateSnapshot === 'function') {
      if (!acceptHostStateSnapshot(data) && state.data.state_revision !== data.state_revision) throw new Error('Rejected fixture snapshot');
      render();
    } else applyStateSnapshot(data);
  }, snapshot);
  await page.waitForFunction(revision => state.data.state_revision === revision, snapshot.state_revision, {timeout:3000});
}

function currentSong(snapshot, ready = false) {
  const current = {...snapshot.playlist.shift(), cache_status:ready ? 'ready' : 'failed',
    local_video:ready ? {} : {reason:'file_gone', detail:'permission_lost'}, artifact_set_id:ready ? 'prepared' : '',
    selected_audio_variant_id:ready ? 'one' : '', video_media_url:ready ? '/media/video' : '',
    audio_variants:ready ? [{id:'one', audio_url:'/media/audio'}] : []};
  return {current_item:current, playback_generation:snapshot.playback_generation + 1,
    playback_program:{item_id:current.id, item_incarnation_id:current.item_incarnation_id,
      selected_audio_variant_id:current.selected_audio_variant_id, artifact_set_id:current.artifact_set_id || null}};
}

for (const engine of [chromium, webkit]) {
  test(engine.name() + ' local selection and snapshot artwork', async t => {
    const browser = await engine.launch();
    t.after(() => browser.close());
    await t.test('only a terminal error for the still selected file returns focus to Choose', async t => {
      const app = await open(browser, {transfers:false});
      const {page} = app;
      t.after(() => page.close());
      await app.navigate('quick');
      const choose = page.locator('#local-video-choose'), submit = page.locator('#queue-next-button');
      const filename = page.locator('.local-video-filename');
      await page.fill('#url-input', 'draft');
      for (const [code, path, key] of [
        ['invalid_file', prefix+'register', 'localVideo.invalid'],
        ['file_gone', '/api/playlist/add', 'localVideo.fileGone'],
        ['permission', prefix+'register', 'localVideo.permission'],
        ['busy', prefix+'register', 'display.reason.busy'],
      ]) {
        await page.route('**'+path, route => route.fulfill({status:409, json:{ok:false, code}}), {times:1});
        await choose.click();
        await submit.click();
        await page.locator('#app-toast').filter({hasText:messages.zh[key]}).waitFor({timeout:3000});
        if (code === 'busy') {
          assert.ok(await filename.isVisible());
          assert.equal(await choose.isVisible(), false);
        } else {
          assert.ok(await choose.isVisible());
          assert.equal(await page.inputValue('#url-input'), 'draft');
          assert.ok(await choose.evaluate(button => document.activeElement === button));
        }
      }
      const pending = Promise.withResolvers();
      await page.route('**'+prefix+'register', route => pending.resolve(route), {times:1});
      await submit.click();
      const route = await pending.promise;
      assert.equal(await filename.innerText(), 'Private.mkv');
      await page.click('.local-video-selection button');
      await page.evaluate(() => {
        window.BilikaraLocalVideoPicker.pick = async () => ({name:'New.mkv', grant:'new-grant', size:12});
      });
      await choose.click();
      await route.fulfill({status:403, json:{ok:false, code:'permission'}});
      await page.waitForSelector('#queue-next-button:enabled');
      assert.equal(await filename.innerText(), 'New.mkv');
      assert.equal(await choose.isVisible(), false);
      assert.deepEqual(app.errors, []);
    });
    await t.test('Android directs failed local preparations to Queue only with bottom navigation', async t => {
      const app = await open(browser, {platform:'android', width:360, height:800, transfers:false});
      const {page, snapshot} = app;
      t.after(() => page.close());
      await page.click('[data-android-page="playback"]');
      await update(app, currentSong(snapshot));
      const message = page.locator('#player-frame .empty-state p:first-child');
      for (const language of ['zh','en','ja']) {
        await page.evaluate(value => setLanguage(value), language);
        const text = messages[language];
        assert.equal(await message.textContent(), text['localVideo.cache.stageFailedPhone']);
        assert.ok((await message.textContent()).includes(text['shell.queue']));
        assert.equal(await page.locator('#player-frame .empty-hint').textContent(), text['localVideo.reason.permission_lost']);
      }
      await page.setViewportSize({width:1280, height:800});
      await page.locator('html[data-host-columns="two"]').waitFor({timeout:3000});
      await message.filter({hasText:messages.ja['localVideo.cache.stageFailed']}).waitFor({state:'attached', timeout:3000});
      for (const [width, height] of [[800,1280], [720,1280], [960,600], [360,800]]) {
        await page.setViewportSize({width, height});
        await page.locator('html[data-host-columns="phone"]').waitFor({timeout:3000});
        await message.filter({hasText:messages.ja['localVideo.cache.stageFailedPhone']}).waitFor({timeout:3000});
      }
      snapshot.playlist[0].local_video.cover = 'cover1';
      await update(app, {});
      await page.click('[data-android-page="queue"]');
      assert.equal(await page.locator('.song-cover:visible, .queue-current-cover:visible').count(), 0);
      await page.click('[data-android-page="playback"]');
      const network = {...snapshot.current_item};
      delete network.local_video;
      await update(app, {current_item:network});
      assert.equal(await message.textContent(), messages.ja['player.cacheFailed']);
      assert.deepEqual(app.errors, []);
    });
    await t.test('iPhone playback with bottom navigation directs failed local preparations to Queue', async t => {
      const app = await open(browser, {platform:'ios', width:390, height:844, transfers:false});
      const {page, snapshot} = app;
      t.after(() => page.close());
      await page.click('[data-android-page="playback"]', {timeout:4000});
      await update(app, currentSong(snapshot));
      assert.equal(await page.locator('html').getAttribute('data-host-columns'), 'phone');
      assert.equal(await page.locator('#player-frame .empty-state p:first-child').textContent(),
        messages.zh['localVideo.cache.stageFailedPhone']);
      assert.deepEqual(app.errors, []);
    });
    for (const android of [false, true]) await t.test((android ? 'tablet' : 'desktop') + ' paints late covers without remounting playback or losing focus', async t => {
      const app = await open(browser, {platform:android ? 'android' : undefined, width:android ? 800 : 1280, transfers:false});
      const {page, snapshot} = app;
      t.after(() => page.close());
      // Exercise the real pair of media nodes without asking a decoder to play the fixture.
      await page.route('**/media/**', () => {});
      await update(app, currentSong(snapshot, true));
      await page.evaluate(android => {
        if (android) document.querySelector('[data-android-page="queue"]').click();
        else activateHostWorkspace('queue');
      }, android);
      const row = '.song-item[data-id="item1"]';
      const images = '.queue-current-cover img, ' + row + ' .song-cover img';
      await page.locator(row + ' .menu-toggle').waitFor({timeout:4000});
      assert.equal(await page.locator(images).evaluateAll(nodes => nodes.filter(node => node.hidden).length), 2);
      await page.waitForFunction(() => state.hostPlaybackSession?.ownershipClaimed, null, {timeout:4000});
      await page.locator(row + ' .menu-toggle').focus();
      const before = await page.evaluateHandle(images => ({
        images:[...document.querySelectorAll(images)], focused:document.activeElement,
        video:state.hostPlaybackSession.video, audio:state.hostPlaybackSession.audio,
      }), images);
      snapshot.current_item.local_video.cover = snapshot.playlist[0].local_video.cover = 'cover1';
      snapshot.playlist[1].local_video.cover = '../not-a-cover';
      await update(app, {});
      await page.waitForFunction(images => [...document.querySelectorAll(images)].every(node => node.naturalWidth === 320), images, {timeout:4000});
      assert.equal(await page.locator('.song-item[data-id="item2"] .song-cover img').getAttribute('src'), null);
      assert.deepEqual(await page.evaluate(({images, focused, video, audio}) => ({
        images:images.every(node => node.isConnected && !node.hidden),
        focus:focused.matches('.menu-toggle') && document.activeElement === focused,
        video:video instanceof HTMLVideoElement && state.hostPlaybackSession.video === video,
        audio:audio instanceof HTMLAudioElement && state.hostPlaybackSession.audio === audio,
      }), before), {images:true, focus:true, video:true, audio:true});
      // The transition retains the original row while the live queue gains artwork.
      assert.deepEqual(await page.evaluate(() => {
        const saved = state.playbackAmbience;
        state.playbackAmbience = true;
        const frozen = {...state.data.playlist[0], local_video:{}};
        const host = presentationSongState(frozen, true).cover;
        const other = presentationSongState({...frozen, id:'another'}, true).cover;
        const replaced = presentationSongState({...frozen, item_incarnation_id:'new'}, true).cover;
        const audience = presentationSongState(frozen, false).cover;
        state.playbackAmbience = false;
        const off = presentationSongState(frozen, true).cover;
        state.playbackAmbience = saved;
        return {host, audience, off, other, replaced};
      }), {host:'http://localhost'+prefix+'covers/cover1', audience:'', off:'', other:'', replaced:''});
      snapshot.playlist[0].local_video.cover = 'stale';
      await update(app, {});
      await page.waitForFunction(row => {
        const image = document.querySelector(row + ' .song-cover img');
        return image.hidden || image.hasAttribute('data-artwork-failed');
      }, row, {timeout:4000});
      await page.evaluate(() => { setLanguage('en'); setLanguage('ja'); });
      await update(app, {});
      assert.equal(app.sent(prefix+'covers/stale').length, 1);
      delete snapshot.current_item.local_video.cover;
      await update(app, {});
      assert.equal(await page.locator('.queue-current-cover img').getAttribute('src'), null);
      assert.deepEqual(app.errors, []);
    });
    await t.test('an open detail gets the matching history cover, never another device’s', async t => {
      const app = await open(browser, {transfers:false});
      const {page, catalog, snapshot} = app;
      t.after(() => page.close());
      delete catalog.items[0].cover;
      await app.navigate('search');
      await search(page, '晴天');
      await page.locator(card).first().click();
      const facts = page.locator('.local-video-facts');
      // Opening the dialog focuses Close on the next frame. Let it finish before moving focus.
      await page.locator('.song-detail-view:not(.hidden) [data-song-detail-close]:focus').waitFor({timeout:4000});
      const record = snapshot.history[0].local_video;
      record.file_id = catalog.items[0].file_id;
      record.cover = 'cover1';
      await update(app, {});
      assert.equal(await facts.locator('img').count(), 0);
      const request = page.locator('.song-detail-view:not(.hidden) [data-song-detail-request]');
      await request.focus();
      record.device = catalog.items[0].device;
      await update(app, {});
      await page.waitForFunction(() => document.querySelector('.local-video-cover')?.naturalWidth === 320, null, {timeout:3000});
      assert.ok(await request.evaluate(button => button === document.activeElement));
      delete record.cover;
      await update(app, {});
      assert.equal(await facts.locator('img').count(), 0);
      await update(app, {session_history:[{local_video:{...record, cover:'cover1'}}]});
      assert.equal(await facts.locator('img').count(), 1);
      await update(app, {session_history:[]});
      assert.equal(await facts.locator('img').count(), 0);
      snapshot.playlist[0].media_source = {provider:'local', device_id:record.device.id, file_id:record.file_id};
      snapshot.playlist[0].local_video.cover = 'cover1';
      await update(app, {});
      assert.equal(await facts.locator('img').count(), 1);
      assert.ok(await request.evaluate(button => button === document.activeElement));
      assert.deepEqual(app.errors, []);
    });
    await t.test('LAN artwork follows the same queue row to current and disappears on withdrawal', async t => {
      const app = await open(browser, {remote:true, transfers:false});
      const {page, snapshot} = app;
      t.after(() => page.close());
      // Exercise a detail carrying the queue identity. An ordinary search result
      // has only device/file IDs, which cannot be inferred from LAN queue rows.
      const {id, item_incarnation_id} = snapshot.playlist[0];
      await page.evaluate(video => searchDetailController.openLocal(video),
        {...app.catalog.items[0], id, item_incarnation_id, cover:undefined});
      const cover = page.locator('.local-video-facts .local-video-cover');
      snapshot.playlist[1].local_video.cover = 'cover1';
      await update(app, {});
      assert.equal(await cover.count(), 0);
      snapshot.playlist[0].local_video.cover = 'cover1';
      await update(app, {});
      assert.equal(await cover.count(), 1);
      await update(app, currentSong(snapshot));
      assert.equal(await cover.count(), 0);
      snapshot.current_item.local_video.cover = 'cover1';
      await update(app, {});
      assert.equal(await cover.count(), 1);
      await page.waitForFunction(() => document.querySelector('#playback-dock-cover-image')?.naturalWidth === 320, null, {timeout:4000});
      const images = page.locator('#playback-dock-cover-image, #playback-sheet-cover-image');
      assert.ok(await images.evaluateAll(nodes => nodes.length === 2 && nodes.every(node => node.src.endsWith('/covers/cover1'))));
      delete snapshot.capabilities.local_videos;
      await update(app, {});
      await page.waitForFunction(() => !document.querySelector('#playback-dock-cover-image').hasAttribute('src'), null, {timeout:4000});
      assert.ok(await images.evaluateAll(nodes => nodes.every(node => !node.hasAttribute('src'))));
      assert.equal(await cover.count(), 0);
      assert.deepEqual(app.errors, []);
    });
  });
  test(engine.name() + ' local videos in the production pages', async t => {
    const browser = await engine.launch();
    t.after(() => browser.close());
    for (const remote of [false, true]) {
      const client = remote ? 'Remote' : 'Host';
      await t.test(client + ' keeps the original library with an older Host', async t => {
        const app = await open(browser, {remote, enabled:false});
        const {page} = app;
        t.after(() => page.close());
        await app.navigate('search');
        assert.equal(await page.locator('[data-i18n="search.localLibrary"]').first().innerText(), '本地曲库');
        await app.wait('/api/gatcha/search', () => search(page, 'old'));
        assert.equal(await page.locator('#local-video-choose, .local-video-frame').count(), 0);
        assert.ok(!app.calls.some(call => call.path.startsWith(prefix)));
        assert.deepEqual(app.errors, []);
      });
      await t.test(client + ' renders the queue and history, browses devices, retries and asks only for a transfer', async t => {
        const app = await open(browser, {remote});
        const {page} = app;
        t.after(() => page.close());
        const row = remote ? '.queue-item' : '.song-item', note = remote ? '.queue-note' : '.song-note';
        const retry = remote ? '.queue-retry-button' : '.song-retry-button';
        if (!remote) await page.evaluate(() => activateHostWorkspace('queue', {inputOrigin:'programmatic'}));
        for (const lang of ['zh','en','ja']) {
          await page.evaluate(value => setLanguage(value), lang);
          const keys = ['waiting','receiving','offline','interrupted','cancelled','unsupported','storage','fileGone'];
          for (const [i, key] of keys.entries()) {
            const line = messages[lang][key === 'storage' ? 'cache.reason.storage' : 'localVideo.' + key];
            const label = page.locator(row + '[data-id="item'+i+'"] ' + note).first();
            await label.waitFor(); // The Remote draws its list a moment after the snapshot.
            assert.equal(await label.innerText(), line.replace('{device}', '小明的手机'));
          }
          assert.match(await page.locator('.history-count').first().textContent(), new RegExp(messages[lang]['localVideo.tab']));
        }
        assert.equal(await page.locator(row + '[data-id="item2"] ' + retry + ':not(.hidden)').count(), 1);
        assert.equal(await page.locator(row + '[data-id="item5"] ' + retry + ':not(.hidden)').count(), 0);
        const retried = await app.wait('/api/cache/retry', async () => {
          await page.locator(row + '[data-id="item2"] ' + retry).evaluate(button => button.click());
          if (remote) await page.click('#duplicate-request-confirm');
        });
        assert.equal(retried.body.item_id, 'item2');
        assert.equal(retried.body.expected_item_incarnation_id, 'inc2');
        await page.evaluate(() => setLanguage('zh'));
        if (!remote) await page.evaluate(() => activateHostWorkspace('request', {inputOrigin:'programmatic'}));
        await app.navigate('search');
        await page.locator(card).first().waitFor();
        assert.equal(await page.locator(card).count(), remote ? 3 : 2);
        assert.equal(await page.locator(card).first().evaluate(node => getComputedStyle(node).borderTopLeftRadius), '16px');
        app.fail = true;
        await search(page, '晴天');
        app.fail = false;
        await page.click(current + ' [data-browse-retry]');
        await page.locator(card).first().waitFor();
        await search(page, 'no hits');
        await page.waitForSelector(current + ' .search-empty:not(.is-failed)');
        app.splitRevision = 2;
        await search(page, '-');
        await page.locator(card + ':disabled').waitFor();
        assert.equal(app.splitRevision, 0);
        assert.equal(await page.locator(card + ':disabled').count(), 1);
        await page.locator(card).first().click();
        await page.waitForSelector('.local-video-facts');
        assert.equal(await page.locator('.song-detail-hero:visible,.song-detail-cover:visible,[data-song-detail-bilibili-link]:visible').count(), 0);
        const facts = await page.locator('.local-video-facts').innerText();
        assert.ok(facts.includes(messages.zh["localVideo.hint.cast"]));
        assert.match(facts, /1\.5 GB/);
        if (remote) assert.doesNotMatch(facts, /KTV|4:29|音轨/);
        else assert.match(facts, /KTV[\s\S]*4:29[\s\S]*2 条/);
        const add = '/api/playlist/add';
        const first = await app.wait(add, () => page.click('.song-detail-view:not(.hidden) [data-song-detail-next]'));
        assert.deepEqual(first.body, requestBody('desk','one','next'));
        await page.waitForSelector('.local-video-facts', {state:'detached'});
        await page.locator(card).nth(1).click();
        await page.click('.song-detail-view:not(.hidden) [data-song-detail-request]');
        assert.match(await page.locator(dialog).innerText(), /1\.6 GB/);
        await page.click('.local-video-actions button:first-child');
        await page.waitForSelector('.song-detail-view:not(.hidden) [data-song-detail-request]:enabled');
        assert.equal(app.sent(add).length, 1);
        await page.click('.song-detail-view:not(.hidden) [data-song-detail-request]');
        const next = await app.wait(add, () => page.click('.local-video-actions button:last-child'));
        assert.deepEqual(next.body, requestBody('phone','two','tail'));
        await page.waitForSelector('.local-video-facts', {state:'detached'});
        await page.locator('#history-list [data-action="history-next"]').first().evaluate(button => button.click());
        await page.waitForSelector(dialog);
        const replay = await app.wait(add, () => page.click('.local-video-actions button:last-child'));
        assert.deepEqual(replay.body, requestBody('phone','two','next'));
        assert.equal(app.sent(prefix+'register').length, 0);
        await search(page, '');
        await page.locator(card).last().click();
        await page.waitForSelector('#local-video-back');
        assert.equal(await page.getAttribute('#search-query', 'placeholder'), '在这台设备的视频里搜索');
        assert.equal(await page.locator('.local-video-path .settings-tool-button:visible').count(), 0);
        await page.click('#local-video-back');
        await manage(page);
        assert.equal(await page.getAttribute('#search-query', 'placeholder'), '在本机视频里搜索');
        assert.equal(await page.locator(dialog + ' [role="switch"]').count(), remote ? 1 : 2);
        if (remote) {
          assert.match(await page.locator(current + ' .search-empty').innerText(), /「管理」中选择文件/);
          await page.locator('.local-video-row input[type=file]').first().setInputFiles(file);
          await page.locator('.local-video-folder').waitFor();
          assert.equal(app.sent(prefix+'share').length, 0);
          const share = await app.wait(prefix+'share', () => page.click('.local-video-row .cache-preview-field'));
          assert.deepEqual(Object.keys(share.body.items[0]).sort(), ['file_id','size','title']);
          assert.equal(share.body.items[0].title, 'Test');
          assert.ok(share.body.final && share.body.sharing);
        } else {
          assert.match(await page.locator(dialog).innerText(), /KTV[\s\S]*重新授权/);
          const unreadable = page.locator('.local-video-folder').filter({hasText:'MV'}).locator('span');
          assert.ok(await unreadable.evaluate(note => {
            const token = getComputedStyle(note).getPropertyValue('--danger-text').trim();
            const probe = document.createElement('span');
            probe.style.color = token;
            note.append(probe);
            const matches = token && getComputedStyle(note).color === getComputedStyle(probe).color;
            probe.remove();
            return matches;
          }));
          await page.focus('#local-video-add-folder');
          const addFolder = await app.wait(prefix+'add', () => page.click('.local-video-row:first-child button'));
          assert.deepEqual(addFolder.body, {grant:'folder-grant',expected_revision:3});
          await page.waitForSelector('#local-video-add-folder:enabled:focus');
          const extra = page.locator('.local-video-row').filter({hasText:'New'});
          await extra.locator('button').focus();
          await app.wait(prefix+'remove', () => extra.locator('button').click());
          await page.waitForSelector('#local-video-remove-folder2:focus');
          await page.focus('#local-video-sharing');
          const setting = await app.wait(prefix+'settings', () => page.locator('.local-video-row .cache-preview-field').first().click());
          assert.deepEqual(setting.body, {expected_revision:5,sharing:true});
          await page.waitForSelector('#local-video-sharing:enabled:focus', {state:'attached'});
          await page.focus('#local-video-refresh');
          await app.wait(prefix+'update', () => page.click('.local-video-row:last-child button'));
          await page.waitForSelector('#local-video-refresh:enabled:focus');
          // Escape belongs to the open dialog even if a repaint dropped focus.
          await page.evaluate(() => document.activeElement.blur());
        }
        await page.keyboard.press('Escape');
        await page.waitForSelector(dialog, {state:'detached'});
        assert.ok(await page.locator('.local-video-path .settings-tool-button').isVisible());
        if (remote) {
          await search(page, 'teST');
          await page.locator(card).first().waitFor();
          assert.equal(await page.locator(card).count(), 1);
          assert.equal(app.sent(prefix+'search').some(({params}) => params.q === 'teST'), false);
        }
        assert.deepEqual(app.errors, []);
      });
      await t.test(client + ' explains a late unsupported verdict on a previously selectable song', async t => {
        const app = await open(browser, {remote});
        const {page} = app;
        t.after(() => page.close());
        await app.navigate('search');
        await search(page, '-');
        await page.locator(card).first().click();
        await page.route('**/api/playlist/add', route => route.fulfill({
          status:422, json:{ok:false, code:'unsupported', error:'unsupported'},
        }));
        await page.click('.song-detail-view:not(.hidden) [data-song-detail-request]');
        await page.locator('#app-toast').filter({hasText:'不支持的格式'}).waitFor({timeout:5000});
        assert.deepEqual(app.errors, []);
      });
      await t.test(client + ' keeps the duration or size and scrolls only the second title line', async t => {
        const app = await open(browser, {remote, width:remote ? 320 : 1280});
        const {page, catalog} = app;
        t.after(() => page.close());
        const song = catalog.items[remote ? 1 : 0];
        song.title = '动漫歌曲🎤'.repeat(24);
        if (remote) song.device.name = '小红的手机'.repeat(12);
        else song.folder = '动漫歌曲'.repeat(15);
        await app.navigate('search');
        await page.locator(card).first().waitFor();
        assert.equal(await page.locator(card + ' .request-card-title-track').count(), 0);
        if (remote) await search(page, '动漫歌曲');
        else await page.locator(card).first().click();
        const first = page.locator(card).first();
        await first.locator('.local-video-measure').waitFor();
        await first.scrollIntoViewIfNeeded();
        await first.locator('.is-card-title-visible .request-card-title-remainder.is-text-marquee-loop').waitFor();
        const result = await first.evaluate(node => {
          const source = node.querySelector('.local-video-source'), measure = node.querySelector('.local-video-measure');
          const [top, bottom] = node.querySelector('.follow-up-name').children;
          return {
            ellipsis: source.scrollWidth > source.clientWidth && getComputedStyle(source).textOverflow === 'ellipsis',
            value: measure.innerText,
            fits: measure.scrollWidth <= measure.clientWidth + 1
              && measure.getBoundingClientRect().right <= measure.parentNode.getBoundingClientRect().right + 1,
            title: top.textContent + bottom.firstElementChild.textContent,
            manual: getComputedStyle(bottom).overflowX === 'auto' && bottom.scrollWidth > bottom.clientWidth,
            hidden: bottom.querySelector('.text-marquee-copy').getAttribute('aria-hidden'),
          };
        });
        assert.deepEqual(result, {ellipsis:true, value:remote ? '· 1.6 GB' : '· 4:29', fits:true,
          title:song.title, manual:true, hidden:'true'});
        await page.emulateMedia({reducedMotion:'no-preference'});
        assert.deepEqual(await first.locator('.follow-up-name').evaluate(node => {
          const [top, bottom] = node.children, track = getComputedStyle(bottom.firstElementChild);
          return [getComputedStyle(top).animationName, track.animationName, track.animationPlayState];
        }), ['none','text-marquee-loop','running']);
        assert.deepEqual(app.errors, []);
      });
    }
    for (const remote of [false, true]) {
      await t.test((remote ? 'Remote' : 'Host') + ' without transfers keeps the list of the Host and offers nothing that travels', async t => {
        const app = await open(browser, {remote, transfers:false});
        const {page, catalog, folders} = app;
        t.after(() => page.close());
        catalog.items.splice(1, 1);
        folders.sharing = true;
        await app.navigate('quick');
        await page.locator('#url-input').waitFor();
        assert.equal(await page.locator('#local-video-choose:visible').count(), remote ? 0 : 1);
        await app.navigate('search');
        await page.locator(card).first().waitFor();
        // The Remote has no files: its own empty device is left out.
        if (remote) assert.deepEqual(await page.locator(card + ' .local-video-device-name').allInnerTexts(), ['Host', '小明的手机']);
        await page.locator(card).first().click();
        await page.waitForSelector('#local-video-back');
        await page.locator(card + ' .follow-up-name').first().waitFor();
        assert.equal(await page.locator('.local-video-path .settings-tool-button:visible').count(), remote ? 0 : 1);
        if (!remote) {
          await page.click('.local-video-path .settings-tool-button');
          await page.waitForSelector('#local-video-sharing', {state:'attached'});
          assert.deepEqual(await page.locator(dialog + ' [role="switch"]').evaluateAll(nodes => nodes.map(node => node.id)),
            ['local-video-sharing']);
          assert.equal(await page.locator('#local-video-share-help').textContent().then(text => text.replace(/\s/g, '')),
            messages.zh['localVideo.shareListHelp']);
          await page.keyboard.press('Escape');
        }
        await page.locator(card).first().click();
        await page.waitForSelector('.local-video-facts');
        assert.equal(await page.locator('.song-detail-view:not(.hidden) .song-detail-title').innerText(), '晴天');
        assert.equal(await page.locator('.local-video-artist').innerText(), '周杰伦');
        await page.waitForFunction(() => document.querySelector('.local-video-cover')?.naturalWidth === 320);
        const box = await page.locator('.local-video-cover').boundingBox();
        assert.ok(Math.abs(box.width * 9 / 16 - box.height) < 2, JSON.stringify(box));
        const added = await app.wait('/api/playlist/add', () => page.click('.song-detail-view:not(.hidden) [data-song-detail-request]'));
        assert.deepEqual(added.body, requestBody('desk','one','tail'));
        // A song without a cover and a name that says nothing looks as before.
        delete catalog.items[0].cover; delete catalog.items[0].song; delete catalog.items[0].artist;
        await search(page, '晴天');
        await page.locator(card).first().click();
        await page.waitForSelector('.local-video-facts');
        assert.equal(await page.locator('.local-video-cover, .local-video-artist').count(), 0);
        assert.equal(await page.locator('.song-detail-view:not(.hidden) .song-detail-title').innerText(), '周杰伦 - 晴天');
        for (const action of ['share','register','resume','stop','block']) assert.equal(app.sent(prefix + action).length, 0);
        assert.deepEqual(app.errors, []);
      });
    }
    await t.test('a Host that stops taking files retires the Remote selection', async t => {
      const app = await open(browser, {remote:true});
      const {page} = app;
      t.after(() => page.close());
      await app.navigate('quick');
      await page.locator('.local-video-link input[type=file]').setInputFiles(file);
      await page.waitForSelector('.local-video-selection:visible');
      await page.evaluate(() => BilikaraLocalVideos.sync({...state.data, capabilities:{local_videos:1}}));
      assert.equal(await page.locator('.local-video-selection:visible, #local-video-choose:visible').count(), 0);
      assert.ok(await page.locator('#url-input').isVisible());
      assert.deepEqual(app.errors, []);
    });
    await t.test('English file pickers stay together at the end of the row at 320px', async t => {
      const app = await open(browser, {remote:true, width:320});
      t.after(() => app.page.close());
      await app.page.evaluate(() => setLanguage('en'));
      await app.navigate('search');
      await manage(app.page);
      await checkRowEnd(app.page.locator('.local-video-row').first(), ['Choose files','Choose folder']);
      assert.deepEqual(app.errors, []);
    });
    await t.test('folder updates use whole minutes, hours and days and preserve keyboard focus', async t => {
      const app = await open(browser);
      const {page, folders} = app;
      t.after(() => page.close());
      await app.navigate('search');
      await manage(page);
      await page.setViewportSize({width:320, height:850});
      const row = page.locator('.local-video-row').last();
      for (const [minutes, en, zh, ja] of [
        [1,'1 minute','1 分钟','1 分'], [59,'59 minutes','59 分钟','59 分'],
        [60,'1 hour','1 小时','1 時間'], [424,'7 hours','7 小时','7 時間'],
        [1439,'23 hours','23 小时','23 時間'], [1440,'1 day','1 天','1 日'], [2880,'2 days','2 天','2 日'],
      ]) {
        folders.updated_at = Math.floor(Date.now()/1000) - minutes*60;
        await app.wait(prefix+'update', () => page.locator('#local-video-refresh').press('Enter'));
        await page.waitForSelector('#local-video-refresh:enabled:focus');
        for (const [lang, text] of [['zh',zh+'前更新'],['ja',ja+'前に更新'],['en','Updated '+en+' ago']]) {
          await page.evaluate(lang => setLanguage(lang), lang);
          assert.equal((await row.locator('span').innerText()).replaceAll('\u00a0', ' '), text);
          assert.ok(await page.locator('#local-video-refresh:focus').isVisible());
        }
        await checkRowEnd(row, ['Refresh']);
      }
      for (const [id, next] of [['folder1','remove-folder2'], ['folder2','add-folder']]) {
        await app.wait(prefix+'remove', () => page.locator('#local-video-remove-'+id).press('Enter'));
        await page.waitForSelector('#local-video-'+next+':focus');
      }
      assert.deepEqual(app.errors, []);
    });
    await t.test('Host scan revisions refresh the open folder list through the final notice', async t => {
      const app = await open(browser, {transfers:false});
      const {page, folders} = app;
      t.after(() => page.close());
      folders.updated_at = null;
      const first = folders.folders[0];
      Object.assign(first, {count:0, unsupported:0});
      for (let i = 0; i < 20; i++) folders.folders.push({...first, id:'more'+i, name:'Music '+i});
      await app.navigate('search');
      await manage(page);
      const sync = revision => page.evaluate(revision => {
        state.data.local_videos.revision = revision;
        BilikaraLocalVideos.sync(state.data);
      }, revision);
      const age = page.locator('.local-video-row').last().locator('span');
      const count = page.locator('.local-video-folder span').first();
      assert.equal(await age.innerText(), messages.zh['localVideo.never']);
      assert.equal(await count.innerText(), '0 首');
      const original = await page.evaluate(() => {
        const body = document.querySelector('.local-video-body');
        window.focusedRemove = document.querySelector('#local-video-remove-more12');
        window.focusedRemove.focus({preventScroll:true});
        body.scrollTop = body.scrollHeight / 2;
        return body.scrollTop;
      });
      assert.ok(original > 0);
      // Delay the first progress response until after the final notice.
      const gate = Promise.withResolvers();
      const started = Promise.withResolvers();
      await page.route('**/api/local-videos/folders*', async route => {
        const data = structuredClone(folders);
        started.resolve();
        await gate.promise;
        await route.fulfill({json:{ok:true, data}});
      }, {times:1});
      first.count = 2;
      await sync(8);
      await started.promise;
      Object.assign(first, {count:10, unsupported:2});
      folders.updated_at = Math.floor(Date.now()/1000) - 120;
      await sync(9);
      await sync(9);
      await app.wait(prefix+'folders', () => gate.resolve());
      await page.getByText('10 首 · 2 个不支持的格式', {exact:true}).waitFor();
      assert.equal(await age.innerText(), '2 分钟前更新');
      assert.deepEqual(await page.evaluate(() => [
        document.activeElement === window.focusedRemove, document.querySelector('.local-video-body').scrollTop,
      ]), [true, original]);
      assert.equal(app.sent(prefix+'folders').length, 2); // initial and trailing reads
      assert.equal(app.sent(prefix+'update').length, 0);

      // Notices during an edit must not redraw or enable its controls.
      const saving = Promise.withResolvers();
      const release = Promise.withResolvers();
      await page.route('**/api/local-videos/update', async route => {
        saving.resolve();
        await release.promise;
        await route.fallback();
      }, {times:1});
      await page.locator('#local-video-refresh').press('Enter');
      await saving.promise;
      first.count = 13;
      await sync(10);
      await sync(11);
      assert.ok(await page.locator('#local-video-refresh').isDisabled());
      assert.equal(await count.innerText(), '10 首 · 2 个不支持的格式');
      release.resolve();
      await page.waitForSelector('#local-video-refresh:enabled:focus');
      assert.equal(await count.innerText(), '13 首 · 2 个不支持的格式');
      assert.equal(app.sent(prefix+'folders').length, 3);
      assert.deepEqual(app.errors, []);
    });
    await t.test('the transfer question starts one byte above 1 GB', async t => {
      const app = await open(browser, {remote:true});
      const {page, catalog} = app;
      t.after(() => page.close());
      catalog.items = [0, 1].map(i => ({...catalog.items[1], file_id:'edge' + i, title:'Boundary ' + i, size:1024 ** 3 + i}));
      await app.navigate('search');
      await page.locator(card).first().waitFor();
      await search(page, 'Boundary');
      const action = '.song-detail-view:not(.hidden) [data-song-detail-request]';
      await page.locator(card).first().click();
      const added = await app.wait('/api/playlist/add', () => page.click(action));
      assert.deepEqual(added.body, requestBody('phone','edge0','tail'));
      await page.waitForSelector('.local-video-facts', {state:'detached'});
      await page.locator(card).nth(1).click();
      await page.click(action);
      await page.waitForSelector(dialog);
      await page.keyboard.press('Escape');
      await page.waitForSelector(action + ':enabled');
      assert.equal(app.sent('/api/playlist/add').length, 1);
      assert.deepEqual(app.errors, []);
    });
    await t.test('a long Remote list reads the requested page and retires on a capability change', async t => {
      const app = await open(browser, {remote:true, width:440});
      const {page, catalog} = app;
      t.after(() => page.close());
      catalog.items = Array.from({length:59}, (_, i) => ({...catalog.items[1], title:'Song ' + i, file_id:'id' + i}));
      catalog.items[0].title += ' 动漫歌曲'.repeat(20);
      await app.navigate('search');
      await page.locator(card).first().waitFor();
      await search(page, 'Song');
      await page.locator(card).first().waitFor();
      assert.equal(await page.locator(card).count(), 12);
      const longTitle = page.locator(card).first().locator('.follow-up-name.is-card-title-overflowing');
      await longTitle.waitFor();
      await page.click(current + ' [data-page-action=next]');
      await page.locator(card).filter({hasText:'Song 12'}).waitFor();
      await page.click(current + ' [data-page-action=previous]');
      await longTitle.locator('.is-text-marquee-loop').waitFor();
      assert.equal(await longTitle.evaluate(title => title.firstElementChild.textContent
        + title.querySelector('.request-card-title-track').textContent), catalog.items[0].title);
      catalog.revision++;
      catalog.items[0].title = 'Song reloaded';
      await page.click(current + ' [data-page-action=last]');
      await page.locator(card).filter({hasText:'Song reloaded'}).waitFor();
      assert.deepEqual(app.sent(prefix+'search').slice(-2).map(req => req.params.offset), ['48', '0']);
      await page.click(current + ' [data-page-action=last]');
      await page.locator(card).filter({hasText:'Song 58'}).waitFor();
      assert.equal(app.sent(prefix+'search').at(-1).params.offset, '48');
      await page.evaluate(() => BilikaraLocalVideos.sync({...state.data,capabilities:{local_videos:2}}));
      assert.equal(await page.locator('#local-video-choose,.local-video-frame').count(), 0);
      assert.equal(await page.locator('[data-remote-search-mode=local]').innerText(), '本地曲库');
      assert.deepEqual(app.errors, []);
    });
    await t.test('Host quick selection preserves the draft and sends only an opaque grant', async t => {
      const app = await open(browser);
      const {page} = app;
      t.after(() => page.close());
      await app.navigate('quick');
      await page.fill('#url-input','draft');
      await page.evaluate(() => {
        const original = window.BilikaraLocalVideoPicker.pick;
        window.BilikaraLocalVideoPicker.pick = async () => {
          window.BilikaraLocalVideoPicker.pick = original;
          return {name:'Private.mkv', grant:'/private/Private.mkv', size:9};
        };
      });
      await page.click('#local-video-choose');
      await page.waitForSelector('#local-video-choose:enabled');
      assert.equal(await page.locator('.local-video-selection').isVisible(), false);
      assert.equal(app.sent(prefix+'register').length, 0);
      await page.click('#local-video-choose');
      assert.equal(await page.locator('.local-video-filename').innerText(), 'Private.mkv');
      await page.click('.local-video-selection button');
      assert.equal(await page.inputValue('#url-input'), 'draft');
      await page.click('#local-video-choose');
      const result = await app.wait('/api/playlist/add', () => page.click('#queue-next-button'));
      assert.deepEqual(result.body, requestBody('desk','single','next'));
      assert.deepEqual(app.sent(prefix+'register')[0].body, {grant:'file-grant'});
      assert.doesNotMatch(JSON.stringify(app.calls), /Private\.mkv/);
      assert.deepEqual(app.errors, []);
    });
    await t.test('a LAN page serves only requested bytes, stops, reselects and handles a refused block', async t => {
      const app = await open(browser, {remote:true, width:320});
      const {page} = app;
      t.after(() => page.close());
      await app.navigate('quick');
      await page.locator('.local-video-link input[type=file]').setInputFiles(file);
      const result = await app.wait('/api/playlist/add', () => page.click('#request-form [type=submit]'));
      const entry = app.sent(prefix+'register')[0].body;
      assert.deepEqual(entry, {title:'Test',size:9,file_id:result.body.local_video.file_id});
      assert.deepEqual(result.body, requestBody('self',entry.file_id,'tail'));
      const send = (i, override = {}) => app.event({...fixture('events')[i], file_id:entry.file_id, ...override});
      await send(0);
      assert.match(await page.locator('.local-video-sending').innerText(), /Alice.*Test/);
      assert.ok(await page.locator('.local-video-sending').evaluate(row => {
        const tabs = row.nextElementSibling;
        const gap = tabs.getBoundingClientRect().top - row.getBoundingClientRect().bottom;
        return Math.abs(gap - parseFloat(getComputedStyle(tabs).marginBottom)) <= 1 && gap > 0;
      }));
      const block = prefix+'block', stop = prefix+'stop';
      await app.wait(block, () => send(1));
      await send(2);
      assert.match(await page.locator('.local-video-sending').innerText(), /投屏/);
      await app.wait(block, () => send(3));
      await app.wait(block, () => send(4));
      const blocks = app.sent(block);
      assert.deepEqual(blocks.map(call => [call.params.offset,call.body.toString()]), [['0','123'],['3','456'],['6','789']]);
      for (const call of blocks) {
        assert.equal(call.headers['content-type'], 'application/octet-stream');
        assert.ok(call.headers['x-bilikara-client']);
        assert.deepEqual(Object.keys(call.params).sort(), ['block_id','offset','transfer_id']);
      }
      await send(5);
      await send(6);
      const gone = await app.wait(stop, () => send(1, {seq:8,transfer_id:'gone'}));
      assert.deepEqual(gone.body, {transfer_id:'gone',reason:'file_gone'});
      await send(7, {seq:9});
      const [picker] = await Promise.all([page.waitForEvent('filechooser'), page.click('.local-video-sending button:first-of-type')]);
      await app.wait(prefix+'resume', () => picker.setFiles(file));
      await send(0, {seq:10, transfer_id:'tx2'});
      const cancel = await app.wait(stop, () => page.click('.local-video-sending button:last-child'));
      assert.deepEqual(cancel.body, {transfer_id:'tx2',reason:'cancelled'});
      app.refuse = true;
      await app.wait(block, () => send(3, {seq:11, transfer_id:'tx3'}));
      await page.waitForSelector('.local-video-sending', {state:'hidden'});
      await send(4, {seq:12, transfer_id:'tx3'});
      assert.equal(app.sent(block).length, 4);
      assert.doesNotMatch(JSON.stringify(app.calls), /Test\.mkv|webkitRelativePath|fakepath|file:\/\//i);
      assert.deepEqual(app.errors, []);
    });
    await t.test('public rooms receive only the title and reject even a stray capability or private event', async t => {
      const app = await open(browser, {remote:true, internet:true});
      const {page} = app;
      t.after(() => page.close());
      await app.navigate('search');
      await page.evaluate(() => BilikaraLocalVideos.sync({...state.data,capabilities:{local_videos:1}}));
      await app.event(fixture('events')[1]);
      assert.equal(await page.locator('.queue-title').first().textContent(), 'Video 1');
      assert.doesNotMatch(await page.locator('body').innerText(), /小明的手机|本地视频|本机视频/);
      assert.equal(await page.locator('.local-video-frame,#local-video-choose,#local-video-dialog,.local-video-sending').count(), 0);
      assert.ok(!app.calls.some(call => call.path.startsWith(prefix)));
      assert.deepEqual(app.errors, []);
    });
  });
}
