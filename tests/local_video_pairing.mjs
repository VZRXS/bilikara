// Both versions use their own pages and asset lists. Only the public room's
// signaling/data channels and the shell's offer of the chosen folder are local
// substitutes. The native dispatch, LAN, SSE, search and media services run.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, readdirSync, statSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {root} from './desktop_construction_support.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts, waitFor} from './native_host_support.mjs';
import {TransportFixture, transportVideos} from './native_transport_support.mjs';
import {checkRestrictedReply, localLibrary, playedRecords} from './local_video_records_support.mjs';
import {addFolder, folders, requestSong, scanned, search as songs, share} from './local_video_host_support.mjs';
import {cases, generate} from './local_video_cache_fixtures.mjs';
import {until} from './local_video_browser_support.mjs';

const title = 'Duet in May';
const privateFields = /PRIVATE-|local:host:|file_id|Voice [13]|\/media\//;

async function register(fixture) {
  const directory = path.join(fixture.home, 'PRIVATE-FOLDER');
  mkdirSync(directory);
  // A song has the name of its file, so two with one name lie in two folders.
  const originals = ['PRIVATE-ONE', 'PRIVATE-TWO'].map((part, index) => {
    const folder = path.join(directory, part), name = title + '.mkv';
    mkdirSync(folder);
    generate(folder, {...cases.find(item => item.name === 'holes.mkv'), name}, 24 + index);
    const file = path.join(folder, name);
    return {file, bytes: readFileSync(file), time: statSync(file).mtimeMs};
  });
  const verify = () => {
    for (const {file, bytes, time} of originals) {
      assert.ok(readFileSync(file).equals(bytes));
      assert.equal(statSync(file).mtimeMs, time);
    }
    assert.equal(fixture.host.outputContains('PRIVATE-'), false);
  };
  const {host} = fixture;
  await addFolder(host, directory);
  await scanned(host);
  const {items} = await songs(host);
  assert.equal(items.length, 2);
  const ids = items.map(item => item.file_id);
  assert.notEqual(...ids);
  const add = (file_id, allow_repeat) => requestSong(host, file_id, {allow_repeat, requester_name:'Fixture ID'});
  // Only a confirmed start followed by a departure creates a history entry.
  const headers = {'X-Bilikara-Client':'paired-history'};
  for (const file_id of ids) {
    await add(file_id, false);
    const state = await waitFor(async () => {
      const s = await fixture.state();
      return s.current_item?.cache_status === 'ready' && s;
    }, 'history item ready');
    const {current_item:item, playback_generation, queue_version} = state;
    assert.ok((await host.api('/api/player/claim-program', {
      playback_generation, item_incarnation_id:item.item_incarnation_id, artifact_set_id:item.artifact_set_id,
    }, headers)).claimed);
    await host.api('/api/player/status', {item_id:item.id, playback_generation, status_sequence:1,
      observed_phase:'playing', is_paused:false, current_time:1, duration:24}, headers);
    await host.api('/api/player/next', {playback_generation, expected_queue_version:queue_version});
  }
  for (const id of ids) await add(id, true);
  await fixture.add(transportVideos[0]);
  const {current_item: first, playlist} = await waitFor(async () => {
    const state = await fixture.state();
    return state.current_item?.cache_status === 'ready' && state.playlist[0]?.cache_status === 'ready' && state;
  }, 'both local items ready', 45000);
  for (const [i, item] of [first, playlist[0]].entries()) {
    assert.equal(item.media_source.file_id, ids[i]);
    assert.equal(item.display_title, title);
    assert.deepEqual(item.audio_variants.map(track => track.page), [1,3]);
  }
  assert.equal(playlist[1].bvid, transportVideos[0]);
  const diagnostic = JSON.stringify(await host.api('/api/diagnostics/native'));
  assert.doesNotMatch(diagnostic, /PRIVATE-|local:host:/);
  for (const id of ids) assert.ok(!diagnostic.includes(id));
  return verify;
}

// Exercise the full response (including error details) on a real split group.
// A missing media fixture cannot cover successful track selection or retry.
export async function checkRegisteredWrites(t) {
  const fixture = await TransportFixture.start(undefined,{videos:[]});
  let verify;
  t.after(async () => {
    try { await fixture.host.close(); verify?.(); }
    finally { await fixture.close(); }
  });
  verify = await register(fixture);
  await share(fixture.host,false);
  const {current_item,playlist} = await fixture.state();
  const ids = [current_item,playlist[0]].map(item => item.media_source.file_id);
  const target = {item_id:current_item.id,expected_item_incarnation_id:current_item.item_incarnation_id};
  for (const lan of [true,false]) {
    const send = async (path,kind,fields) => {
      const response = lan ? await fixture.remoteClient.request('/api/'+path,fields)
        : await fixture.remote(kind,{...fields,expected_revision:(await fixture.state()).revision},
          kind === 'playlist.add' ? 'bulk' : 'control');
      return checkRestrictedReply(response,title,lan ? path : kind,ids);
    };
    const accepted = reply => {
      assert.equal(reply.ok,true,reply.code);
      if (!lan) assert.equal(reply.data.accepted,true,reply.data.code);
      assert.ok((lan ? reply.data : reply.data.data).state_revision);
    };
    const track = item => send('player/audio-variant','player.set_audio_variant',
      {...item,variant_id:current_item.audio_variants[lan ? 1 : 0].id});
    const retry = item => send('cache/retry','cache.retry',{...item,force:true});
    for (const operation of [track,retry]) {
      const stale = await operation({...target,expected_item_incarnation_id:playlist[0].item_incarnation_id});
      assert.ok(lan ? !stale.ok : stale.data?.stale);
    }
    accepted(await track(target));
    const refused = await send('cache/retry','cache.retry',{...target,force:false});
    assert.equal(refused.code,'retry_not_allowed');
    const before = (await fixture.state()).current_item.artifact_set_id;
    accepted(await retry(target));
    await waitFor(async () => {
      const item = (await fixture.state()).current_item;
      return item.cache_status === 'ready' && item.artifact_set_id !== before;
    }, 'local retry published a new group',45000);
    const bvid = transportVideos[lan ? 1 : 2];
    const add = () => send('playlist/add','playlist.add',lan
      ? {url:'https://www.bilibili.com/video/'+bvid}
      : {catalog_item_id:bvid,position:'tail',allow_repeat:false});
    accepted(await add());
    assert.equal((await add()).code,'duplicate_session_request');
  }
}

// Expose the client's existing adapter to an in-memory DataChannel. The
// adapter still issues its own envelopes, receives real Rust responses and
// projects the wire state just as it would after joining a public room.
function roomAdapter(source) {
  return source.replace('})(globalThis);', `
    global.joinTestRoom = (epoch, sequences) => {
      ensureJoinOverlay();
      const channel = () => {
        const decoder = new lowLevel.Decoder();
        return {readyState:"open", bufferedAmount:0, close(){}, send(bytes) {
          for (const message of decoder.consume(bytes)) {
            if (message.type === "ping") handleDataMessage({type:"pong", at:message.at});
            if (message.type === "request") global.dispatchToHost(message.envelope)
              .then(result => handleDataMessage({type:"response", ...result}));
          }
        }};
      };
      Object.assign(state, {epoch, sequences, identity:"Public singer", control:channel(), bulk:channel()});
      handleDataMessage({type:"auth.ok"});
    };
    global.receiveTestState = data => handleDataMessage({type:"state", data});
  })(globalThis);`);
}

async function openRemote(browser, fixture, directory, kind) {
  const {host} = fixture;
  const android = kind === 'android', internet = kind === 'public';
  const context = await browser.newContext({viewport:{width:480,height:900}, reducedMotion:'reduce'});
  const page = await context.newPage(), errors = [], paths = [], operations = [], trackReplies = [];
  page.setDefaultTimeout(12000);
  page.on('pageerror', err => errors.push(err.message));
  const list = readFileSync(path.join(directory, 'scripts/sync_internet_remote_assets.ps1'), 'utf8');
  const block = list.match(/\$files\s*=\s*@\(([\s\S]*?)^\)/m)[1];
  const bundle = new Set([...block.matchAll(/^\s*"([^"]+)",?\s*$/gm)].map(m => m[1]));
  for (const entry of readdirSync(path.join(directory,'static','pic'), {withFileTypes:true})) {
    if (entry.isFile()) bundle.add('pic/' + entry.name);
  }
  assert.ok(!bundle.has('remote-builtin.js'));
  if (android) bundle.add('remote-builtin.js');
  assert.ok(bundle.has('remote.html'));
  for (const file of bundle) assert.ok(statSync(path.join(directory,'static',file)).isFile(), file);
  const read = file => readFileSync(path.join(directory, 'static', file), 'utf8');
  await page.addInitScript(builtin => {
    localStorage.setItem('bilikara.ui.playback-restart-seen.remote.v1', 'true');
    window.fallback = [];
    if (builtin) window.BilikaraRemoteMode = {postMessage: raw => window.fallback.push(JSON.parse(raw).action)};
  }, android);
  if (internet) await page.exposeFunction('dispatchToHost', async envelope => {
    operations.push(envelope.kind);
    const response = await host.api('/api/internet-remote/dispatch',
      {peer_id:'fixture-peer', lane:envelope.lane, message:JSON.stringify(envelope)});
    assert.doesNotMatch(JSON.stringify(response), privateFields);
    if (envelope.kind === 'playback.pause') assert.equal(response.accepted, true);
    if (envelope.kind === 'player.set_audio_variant') {
      trackReplies.push({accepted:response.accepted, code:response.code,
        requested:envelope.body.expected_revision, returned:response.data?.revision});
    }
    return response;
  });
  await page.route('**/*', async route => {
    const url = new URL(route.request().url()), file = url.pathname.slice(1);
    if (url.origin !== host.base) return route.abort();
    paths.push(file);
    if (file === 'remote') {
      const response = internet ? undefined : await route.fetch();
      // Desktop bootstrap sets a Strict cookie and refreshes into /remote.
      // Let the browser commit that document before substituting the page.
      if (response && (await response.text()).includes('http-equiv="refresh"')) return route.fulfill({response});
      let body = read('remote.html');
      if (android) body = body.replace('<html ', '<html data-remote-builtin="android" data-native-host="true" data-theme="dark" data-app-theme="dark" data-app-language="zh" ')
        .replace('<script src="/remote.js" defer></script>', '<script src="/remote-builtin.js" defer></script>\n  $&');
      return route.fulfill({response, contentType:'text/html; charset=utf-8', body});
    }
    if (file.startsWith('api/') || file.startsWith('media/')) {
      if (!internet) return route.continue();
      errors.push('Unexpected direct public request ' + file);
      return route.abort();
    }
    if (!bundle.has(file)) {
      if (file !== 'favicon.ico') errors.push('Unlisted resource ' + file);
      return route.abort();
    }
    if (internet && file === 'remote-transport-client.js') {
      return route.fulfill({contentType:'text/javascript; charset=utf-8', body:roomAdapter(read(file))});
    }
    return route.fulfill({path:path.join(directory, 'static', file)});
  });
  await page.goto(host.base + '/remote' + (internet ? '#room=' + 'R'.repeat(27) + '&join=' + 'J'.repeat(43) : ''));
  await page.waitForFunction(() => typeof activateRemoteRequestView === 'function');
  assert.deepEqual(errors, [], kind + ' resources');
  if (internet) {
    await page.evaluate(([epoch, seq]) => window.joinTestRoom(epoch, seq), [fixture.epoch, fixture.sequences]);
  } else {
    await page.locator('#remote-identity-input').fill(kind + ' singer');
    await page.locator('#remote-identity-submit').evaluate(node => node.click());
  }
  await until(page, () => typeof state !== 'undefined' && state.data?.queue_version && !state.remoteIdentityChecking).catch(err => {
    throw new Error(JSON.stringify({kind, errors, operations, last:paths.slice(-10)}), {cause:err});
  });
  await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  return {page, paths, operations, errors, trackReplies};
}

async function openHost(browser, host) {
  const context = await browser.newContext({viewport:{width:1360,height:900},reducedMotion:'reduce'});
  await context.addCookies([...host.cookies].map(([name,value]) => ({name,value,url:host.base})));
  const page = await context.newPage();
  page.setDefaultTimeout(15000);
  await page.addInitScript(() => localStorage.setItem('bilikara.update.automatic','false'));
  await page.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  await page.goto(host.base + '/');
  await until(page, () => typeof state !== 'undefined' && state.data?.queue_version);
  return page;
}

const selectedPages = page => page.locator('#audio-variant-bar [data-variant-id]').evaluateAll(buttons =>
  buttons.map(button => Number(button.dataset.page)));
const screen = page => page.evaluate(() => ({
  heading: document.querySelector('#current-title').textContent,
  queue: [...document.querySelectorAll('#queue-list .queue-item')].map(row => row.dataset.id),
  history: state.data.history.map(r => r.display_title),
  local: Boolean(state.data.capabilities?.local_videos),
  rating: Boolean(document.querySelector('#open-rating-button')?.getClientRects().length),
  ready: canRemoteControlPlayer(state.data.current_item, frontendPlaybackMode(state.data.playback_mode)),
}));

async function search(remote, older) {
  const {page} = remote;
  if (older) {
    await page.evaluate(() => { activateRemoteRequestView('search'); activateRemoteSearchMode('local'); });
    await page.fill('#search-query', 'Orchard');
    await page.press('#search-query', 'Enter');
    await page.getByText('Orchard recording', {exact:true}).first().waitFor();
  } else {
    await page.evaluate(() => { activateRemoteRequestView('search'); activateRemoteSearchMode('shared'); });
    await page.fill('#shared-search-query', transportVideos[0]);
    await page.press('#shared-search-query', 'Enter');
    await page.locator('#shared-search-results .search-result-item').first().waitFor();
  }
}

async function queueAction(page, id, action) {
  const row = page.locator(`#queue-list .queue-item[data-id="${id}"]`);
  await page.locator('#queue-view-button').click();
  await row.locator('[data-action="toggle-menu"]').click();
  await row.locator(`[data-action="${action}"]`).click();
  if (action === 'remove') await page.locator('#duplicate-request-confirm').click();
}

const everything = '/api/local-videos/search?device_id=host&limit=10';
const ask = (page, path, body) => page.evaluate(async ([path, body]) => {
  const response = await fetch(path, body && {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(body)});
  return {status:response.status, body:await response.json()};
}, [path, body]);

// A request that was sent before the right went and arrives after it.
async function lateAdd(page, file_id) {
  const request = Promise.withResolvers();
  await page.route('**/api/playlist/add', route => { request.resolve(route); }, {times:1});
  const pending = ask(page, '/api/playlist/add',
    {local_video:{device_id:'host', file_id}, position:'tail', allow_repeat:false});
  const route = await request.promise;
  return async () => {
    await route.continue();
    const {status, body} = await pending;
    assert.deepEqual([status, body.code], [404, 'not_found']);
    assert.doesNotMatch(JSON.stringify(body), privateFields);
  };
}

async function emptyHistoryUrls(remote) {
  const {page,paths} = remote;
  const before = paths.length;
  const rows = page.locator('#history-list .history-item');
  assert.equal(await rows.count(), 2);
  for (const row of await rows.all()) {
    assert.equal(await row.locator('[data-action="history-tail"]').getAttribute('data-url'), '');
    await row.locator('[data-action="toggle-menu"]').click();
    await row.locator('[data-action="history-tail"]').click();
    await page.evaluate(() => closeOpenMenus());
  }
  assert.ok(!paths.slice(before).some(p => p.endsWith('/add')), 'an old empty URL never requests a different song');
}

async function reconnectRoom(browser, fixture, pages, room) {
  await room.page.context().close();
  await fixture.host.api('/api/internet-remote/peer/close', {peer_id:'fixture-peer'});
  fixture.epoch = 'w'.repeat(22);
  fixture.sequences = {control:0,bulk:0};
  await fixture.open();
  const fresh = await openRemote(browser, fixture, pages, 'public');
  for (const key of ['paths','operations','errors']) fresh[key].unshift(...room[key]);
  Object.assign(room, fresh);
}

// The desktop transport fixture has no provider media. Use the older Host's
// own offline playback example to commit a real play and receive its SSE.
export async function checkLegacyStats(t, engine) {
  const home = mkdtempSync(path.join(tmpdir(), 'legacy-network-'));
  removeAfterHosts(t, home);
  const media = path.join(root,'tests/fixtures/bbdown');
  const host = await RunningHost.start(process.env.BILIKARA_COMPAT_ALPHA_BINARY, home, [
    home, path.join(process.env.BILIKARA_COMPAT_REMOTE_ROOT,'static'),
    path.join(media,'video.mp4'), path.join(media,'audio.m4a'), '2',
  ], isolatedEnvironment(home), true);
  const browser = await engine.launch({headless:true});
  t.after(() => browser.close());
  const remotes = [];
  const reads = client => client.paths.filter(p => p === 'api/stats/summary').length;
  for (const kind of ['lan','android']) {
    const client = await openRemote(browser, {host}, root, kind);
    const {page} = client;
    assert.equal(await page.evaluate(() => 'played_stats_revision' in state.data), false);
    await page.locator('#history-view-button').click();
    await page.locator('#history-stats-button').click();
    await page.locator('#play-stats .stats-body:not([aria-busy])').waitFor();
    assert.ok(reads(client) > 0);
    remotes.push([client, reads(client)]);
  }
  const {playback_generation, current_item} = await host.api('/api/state');
  const headers = {'X-Bilikara-Client':'history-fixture'};
  assert.ok((await host.api('/api/player/claim-program', {
    playback_generation, item_incarnation_id:current_item.item_incarnation_id,
    artifact_set_id:current_item.artifact_set_id,
  }, headers)).claimed);
  await host.api('/api/player/status', {item_id:current_item.id, playback_generation,
    status_sequence:1, observed_phase:'playing', is_paused:false, current_time:1, duration:90}, headers);
  for (const [client, before] of remotes) {
    await until(client.page, id => state.data.session_played.some(row => row.item_id === id), current_item.id);
    await waitFor(() => reads(client) > before, 'the older Host triggers a row-based refresh');
    assert.deepEqual(client.errors, []);
  }
}

export async function checkNetworkOnly(t, engine) {
  const fixture = await localLibrary(t, process.env.BILIKARA_TRANSPORT_HOST, playedRecords(false));
  const browser = await engine.launch({headless:true});
  t.after(() => browser.close());
  await openHost(browser, fixture.host);
  const lan = await openRemote(browser, fixture, root, 'lan');
  const stats = await openRemote(browser, fixture, root, 'android');
  const legacyRoot = process.env.BILIKARA_COMPAT_REMOTE_ROOT;
  const legacy = legacyRoot && await openRemote(browser, fixture, legacyRoot, 'legacy');
  const clients = [lan, stats, legacy].filter(Boolean);
  const reads = () => stats.paths.filter(p => p === 'api/stats/summary').length;
  for (const remote of clients) {
    await remote.page.locator('#history-view-button').click();
    if (remote === stats) {
      await stats.page.locator('#history-stats-button').click();
      await stats.page.locator('#play-stats .stats-body:not([aria-busy])').waitFor();
    } else {
      await remote.page.evaluate(() => openHistoryExportDialog());
      await remote.page.locator('#history-export-dialog .export-preview-count').waitFor();
    }
  }
  const preview = ({page}) => page.evaluate(() => ({
    count: parseInt(document.querySelector('.export-preview-count').textContent, 10),
    titles: [...document.querySelectorAll('.export-preview-entry')].map(node => node.textContent),
    enabled: !elements.historyExportCsvButton.disabled && !elements.historyExportImageButton.disabled,
  }));
  const original = await preview(lan);
  assert.deepEqual(original, {count:5, titles:['Online-1','Online-2'], enabled:true});
  const initial = reads();
  assert.ok(initial > 0);
  for (const enabled of [false, true, false]) {
    await share(fixture.host, enabled);
    for (const {page} of clients) await until(page, on => Boolean(state.data.capabilities.local_videos) === on, enabled);
    assert.deepEqual(await preview(lan), original);
    if (legacy) {
      // Earlier releases only know the rating window. The file still has five rows.
      const expected = enabled ? 5 : 2;
      await until(legacy.page, n => parseInt(document.querySelector('.export-preview-count').textContent, 10) === n, expected);
      assert.equal((await preview(legacy)).count, expected);
    }
  }
  await stats.page.waitForTimeout(350); // includes the scoped refresh debounce
  assert.equal(reads(), initial);
  for (const {errors} of clients) assert.deepEqual(errors, []);
}

export async function checkPairing(t, engine, pairing) {
  const local = pairing !== 'old-host', older = pairing === 'old-pages';
  const oldRoot = process.env.BILIKARA_COMPAT_REMOTE_ROOT;
  const pages = older ? oldRoot : root;
  const binary = local ? process.env.BILIKARA_TRANSPORT_HOST : process.env.BILIKARA_COMPAT_HOST_BINARY;
  const fixture = await TransportFixture.start(binary, {
    staticDir: path.join(local ? root : oldRoot, 'static'),
    videos: local ? [] : transportVideos.slice(0,3),
    submissions:[{bvid:transportVideos[1], title:'Orchard recording'}],
  });
  let browser, verify;
  t.after(async () => {
    try { await browser?.close(); await fixture.host.close(); verify?.(); }
    finally { await fixture.close(); }
  });
  if (local) verify = await register(fixture);
  const current = await fixture.state(), {host} = fixture;
  const [second, network] = current.playlist;
  browser = await engine.launch({headless:true});
  await openHost(browser, host);
  const lan = await openRemote(browser, fixture, pages, 'lan');
  const app = await openRemote(browser, fixture, pages, 'android');
  const room = await openRemote(browser, fixture, pages, 'public');
  const both = [lan, app], all = [...both, room];
  const publish = async () => {
    const wire = await host.api('/api/internet-remote/state');
    assert.doesNotMatch(JSON.stringify(wire), privateFields);
    await room.page.evaluate(data => window.receiveTestState(data), wire);
  };
  for (const remote of all) {
    const {page} = remote;
    await until(page, () => document.querySelectorAll('#queue-list .queue-item').length === 2);
    const view = await screen(page);
    assert.deepEqual(view.queue, [second.id,network.id]);
    assert.ok(view.heading.includes(current.current_item.display_title));
    assert.equal(view.local, local && remote !== room);
    if (local) {
      assert.equal(view.ready, true);
      assert.equal(view.rating, false);
      assert.equal(await page.locator('#queue-list .queue-title').first().textContent(), title);
      if (remote === room) assert.equal(await page.evaluate(() => state.data.current_item.requester_name), '');
      // Legacy LAN pages derive tracks from Bilibili parts, which local
      // media lacks. The public adapter provides numbered controls.
      assert.deepEqual(await selectedPages(page), older && remote !== room ? [] : [1,3]);
      assert.equal(view.history.filter(song => song === title).length, remote === room ? 0 : 2);
    }
    if (older || !local || remote === room) {
      assert.equal(await page.locator('#remote-search-local_video-tab:not([hidden])').count(), 0);
      await search(remote, older);
      if (older && local && remote !== room) {
        await page.locator('#history-view-button').click();
        await emptyHistoryUrls(remote);
      }
    } else {
      assert.equal((await ask(page, everything)).body.data.matched_count, 2);
    }
  }
  const reads = () => lan.paths.filter(p => p === 'api/stats/summary').length;
  if (older) {
    await lan.page.locator('#history-stats-button').click();
    await waitFor(() => reads() > 0, 'initial legacy statistics read');
  }
  const promote = async () => {
    await app.page.evaluate(() => closeEventStream());
    await queueAction(room.page, network.id, 'move-next');
    await waitFor(async () => (await fixture.state()).playlist[0].id === network.id, 'public move next');
    await app.page.evaluate(() => connectStateStream());
    await reconnectRoom(browser, fixture, pages, room);
    for (const {page} of all) await until(page, id => state.data.playlist[0]?.id === id, network.id);
    assert.equal(await room.page.evaluate(() => state.data.current_item.id), current.current_item.id);
  };
  if (local) {
    // The start of a song moves the state on: pause after it, not before.
    await waitFor(async () => (await fixture.state()).current_item_started, 'playback started', 20000);
    await room.page.evaluate(() => sendPlayerControl('pause'));
    assert.ok(room.operations.includes('playback.pause'));
    await waitFor(async () => !(await fixture.state()).player_control_command, 'Host acknowledged pause');
    await waitFor(async () => (await fixture.state()).player_status?.is_paused, 'playback paused');
    const choose = async (page, number) => {
      const button = page.locator(`#audio-variant-bar [data-page="${number}"]`);
      await button.evaluate(node => node.click());
      if (page === room.page) {
        const reply = await waitFor(() => room.trackReplies[0], 'public track reply');
        assert.equal(reply.accepted, true, JSON.stringify(reply));
      }
      await waitFor(async () => (await fixture.state()).current_item.selected_audio_variant_id.startsWith(`p${number}_`), 'track ' + number);
      await publish();
      for (const remote of all) await until(remote.page, n => state.data.current_item.selected_audio_variant_id.startsWith('p' + n + '_'), number);
      assert.equal((await fixture.state()).current_item.id, current.current_item.id);
    };
    // Unlike the real channel, the in-memory room gets state only when
    // published here. A Host update after pause must reach the versioned
    // track selector before the click, even on an older page.
    // The network song cannot be downloaded here. Each of its attempts moves
    // the state on too, so one of them is held until the track is chosen,
    // unless the last one has failed already.
    const attempt = fixture.gate('playurl');
    try {
      await waitFor(async () => {
        const song = (await fixture.state()).playlist.find(item => item.id === network.id);
        const tracks = song.cache_download_tracks;
        return song.cache_status === 'failed'
          || attempt.entered && tracks.length && tracks.every(track => track.phase === 'resolving');
      }, 'no more news of the network song');
      await host.api('/api/player/key-shift', {key_shift:3});
      await publish();
      await choose(room.page, 3);
    } finally { attempt.release(); }
    assert.equal(room.trackReplies.length, 1);
    await promote();
    assert.equal(await room.page.evaluate(() => state.data.current_item.selected_audio_variant_id), 'p3_track_3');
    assert.equal((await folders(host)).sharing, true);
    const resume = older ? null : await lateAdd(lan.page, second.media_source.file_id);
    await app.page.evaluate(() => closeEventStream());
    for (const [index,enabled] of [false,true,false].entries()) {
      const before = reads();
      await share(host, enabled);
      if (!index) {
        await until(lan.page, () => !state.data.capabilities.local_videos);
        await resume?.();
        assert.deepEqual((await fixture.state()).playlist.map(item => item.id), [network.id,second.id]);
        await app.page.evaluate(() => connectStateStream());
      }
      for (const {page} of both) {
        await until(page, enabled => Boolean(state.data.capabilities.local_videos) === enabled, enabled);
        const view = await screen(page);
        assert.equal(view.ready, true);
        assert.equal(view.history.filter(song => song === title).length, enabled ? 2 : 0);
        await until(page, enabled => document.querySelectorAll('#history-list .history-item').length === (enabled ? 2 : 0), enabled);
        assert.deepEqual(await selectedPages(page), older && enabled ? [] : [1,3]);
        if (!enabled) {
          assert.doesNotMatch(await page.evaluate(() => JSON.stringify(state.data.current_item)), privateFields);
          assert.deepEqual((({status, body}) => [status, body.code])(await ask(page, everything)), [403, 'lan_disabled']);
        }
      }
      if (older) await waitFor(() => reads() > before, 'legacy statistics refresh without played_stats_revision support');
      assert.equal((await fixture.state()).history.length, 2);
      await publish();
      assert.equal((await screen(room.page)).local, false);
    }
    await choose(app.page, 1);
  } else await promote();
  await queueAction(room.page, second.id, 'remove');
  await waitFor(async () => (await fixture.state()).playlist.length === 1, 'public remove');
  await publish();
  await queueAction(room.page, network.id, 'play-now');
  await waitFor(async () => (await fixture.state()).current_item?.id === network.id, 'return to a network song');
  await publish();
  for (const {page, errors, paths} of all) {
    await until(page, id => state.data.current_item?.id === id, network.id);
    assert.equal((await page.evaluate(() => window.fallback.includes('fallback-host-page'))), false);
    assert.ok(!paths.some(file => file.startsWith('media/')));
    if (older || !local || page === room.page) assert.ok(!paths.some(file => file.startsWith('api/local-videos/')));
    assert.deepEqual(errors, []);
  }
  assert.ok(app.paths.includes('remote-builtin.js'));
  assert.ok(room.operations.includes('playlist.move_next') && room.operations.includes('playlist.remove'));
}
