import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { root, runNative } from './desktop_construction_support.mjs';
import { nativeTarget, suffix } from './desktop_construction_expectations.mjs';
import { buildNativeAlpha, buildNativeHost } from './native_runtime_artifacts.mjs';
import { HttpClient, isolatedEnvironment, readPlaybackCheckpoint, RunningHost, waitFor } from './native_host_support.mjs';
import { checkedSeconds, localServer, songMedia, tooLongSeconds, videoFixture } from './video_service_fixture.mjs';
import { csvRows, zipEntries } from './native_export_support.mjs';

import {writeR7Seed} from './queue_r7_support.mjs';

const executable = process.env.BILIKARA_TEST_NATIVE_PACKAGE || process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
assert.ok(path.isAbsolute(executable) && existsSync(executable), 'declared native Host must exist');
const png = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
function home(t) { const result = mkdtempSync(path.join(tmpdir(), 'native business 中文 $() & ')); t.after(() => rmSync(result, { recursive: true, force: true })); return result; }
const start = (directory, env = isolatedEnvironment(directory), assets = path.join(root, 'static')) => RunningHost.start(executable, directory, ['--headless', '--port', '0', '--data-dir', path.join(directory, 'data'), '--static-dir', assets], env);

for (const [firstBind, secondBind] of [['127.0.0.1', '0.0.0.0'], ['0.0.0.0', '127.0.0.1']]) {
  test(`Windows desktop Hosts cannot share a port (${firstBind} then ${secondBind})`, {
    skip: process.platform !== 'win32', timeout: 120000,
  }, async t => {
    const firstHome = home(t), secondHome = home(t);
    const secondEnv = { ...isolatedEnvironment(secondHome), BILIKARA_HOST: secondBind };
    // Give the returning Host a real saved port before the other Host takes it.
    const prior = await start(secondHome, secondEnv);
    const port = new URL(prior.base).port;
    await prior.close();

    const first = await start(firstHome, {
      ...isolatedEnvironment(firstHome), BILIKARA_HOST: firstBind, BILIKARA_PORT: port,
    });
    try {
      assert.equal(new URL(first.base).port, port);
      await assert.rejects(
        start(secondHome, { ...secondEnv, BILIKARA_PORT: port }).then(host => host.close()),
        /startup failed: listen:/,
      );
      // A busy saved port makes the Host choose and remember a new port.
      // Phones need to scan the new QR code because the old URL still uses the busy port.
      const second = await start(secondHome, secondEnv);
      try {
        const replacement = Number(new URL(second.base).port);
        assert.notEqual(replacement, Number(port));
        assert.deepEqual((await second.api('/api/state')).network.port, {
          status: 'fallback', previous: Number(port), value: replacement,
        });
        const saved = JSON.parse(readFileSync(path.join(secondHome, 'data', 'host-network.json'), 'utf8'));
        assert.equal(saved.port, replacement);
        assert.equal((await first.api('/api/state')).network.port.value, Number(port));
      } finally { await second.close(); }
    } finally { await first.close(); }
  });
}

test('manual Next persists A before B starts, even if the Host restarts during the hold', {timeout:300000}, async t => {
  const directory = home(t);
  const fixtures = path.join(root, 'tests/fixtures/bbdown');
  const alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  const args = [directory, path.join(root, 'static'), path.join(fixtures, 'video.mp4'),
    path.join(fixtures, 'audio.m4a'), '3'];
  const startFixture = (extra = {}) => RunningHost.start(alpha, directory, args, {
    ...isolatedEnvironment(directory), ...extra,
  }, true);
  const checkpoint = () => waitFor(() => readPlaybackCheckpoint(directory), 'stable playback checkpoint');
  let host = await startFixture();
  const headers = {'X-Bilikara-Client':'timestamp-fixture'};
  const claim = async state => {
    const {item_incarnation_id, artifact_set_id} = state.current_item;
    assert.equal((await host.api('/api/player/claim-program', {
      playback_generation:state.playback_generation, item_incarnation_id, artifact_set_id,
    }, headers)).claimed, true);
    return state;
  };
  const observe = (state, phase, sequence, time = 0) => host.api('/api/player/status', {
    item_id:state.current_item.id, playback_generation:state.playback_generation, status_sequence:sequence,
    observed_phase:phase, is_paused:phase !== 'playing', current_time:time, duration:90,
    transition_hold:phase === 'ready-paused',
  }, headers);
  const next = state => host.api('/api/player/next', {
    playback_generation:state.playback_generation, expected_queue_version:state.queue_version,
  });
  try {
    await host.api('/api/player/advance-delay', {delay_seconds:3});
    const first = await claim(await host.api('/api/state'));
    await observe(first, 'playing', 1, 1);
    const before = (await checkpoint()).played[0];
    const second = await next(first);
    const committed = await checkpoint();
    assert.equal(committed.current, 'fixture-second');
    assert.equal(committed.played.length, 1);
    assert.equal(committed.played[0].item_id, 'fixture-first');
    assert.equal(committed.played[0].played_at, before.played_at);
    assert.ok(committed.played[0].ended_at >= before.played_at);
    await claim(second);
    await observe(second, 'ready-paused', 1);
    assert.equal((await host.request('/api/player/next', {playback_generation:first.playback_generation})).status, 409);
    assert.deepEqual(await checkpoint(), committed);

    // Interrupt the hold through a real process exit and reopen the checkpoint.
    host.kill();
    await host.finished;
    host = null;
    host = await startFixture({BILIKARA_NATIVE_FIXTURE_REPUBLISH:'1'});
    const restored = await host.api('/api/session/startup-choice', {choice:'continue'});
    await claim(restored);
    assert.deepEqual(await checkpoint(), committed);
    await observe(restored, 'failed', 1);
    assert.deepEqual(await checkpoint(), committed, 'B startup failure cannot create a play');
    await observe(restored, 'playing', 2, .1);
    const started = (await checkpoint()).played;
    assert.equal(started.length, 2);
    assert.deepEqual(started[0], committed.played[0]);
    assert.equal(started[1].item_id, 'fixture-second');
    assert.ok(started[1].played_at >= started[0].ended_at);

    // Skip the next hold before the third song confirms playback.
    const third = await claim(await next(restored));
    assert.equal(third.current_item.id, 'fixture-third');
    await observe(third, 'ready-paused', 1);
    const held = await checkpoint();
    assert.equal(held.played.length, 2);
    assert.ok(held.played[1].ended_at >= started[1].played_at);
    assert.equal((await next(third)).current_item, null);
    assert.deepEqual((await checkpoint()).played, held.played);
  } finally { if (host) await host.close(); }
});

test('ear-monitor audio uses real Range/HEAD, rejects ordinary originals and bounds live responses', {timeout:300000}, async t => {
  const {default:http} = await import('node:http');
  const {buildNativeAlpha} = await import('./native_runtime_artifacts.mjs');
  const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  const directory = home(t), video = path.join(directory, 'video.mp4'), audio = path.join(directory, 'audio.m4a');
  writeFileSync(video, 'video'); writeFileSync(audio, Buffer.alloc(8 * 1024 * 1024, 7));
  const host = await RunningHost.start(binary, directory, [directory, path.join(root, 'static'), video, audio, '3'], isolatedEnvironment(directory), true);
  const held = [];
  const open = (client, url, method='GET') => new Promise((resolve, reject) => {
    const request = http.request(new URL(url, client.base), {method, headers:{Cookie:[...client.cookies].map(([k,v])=>`${k}=${v}`).join('; ')}}, response => {
      response.on('error', ()=>{}); response.pause(); resolve({request,response});
    });
    request.on('error', reject); request.end();
  });
  try {
    const remotes = [];
    for (let i=0;i<7;i++) {
      const remote = new HttpClient(host.base); await remote.request('/remote');
      await remote.api('/api/remote-identity/register', {name:'Alice',claim:true}); remotes.push(remote);
    }
    const listing = await remotes[0].api('/api/ear-monitor/tracks');
    assert.deepEqual(listing.items.map(item=>item.role), ['current','next']);
    const track = listing.items[0].tracks[0], url = track.url;
    assert.equal(track.delivery, 'original'); assert.equal('original_url' in track, false);
    const range = await remotes[0].request(url, undefined, {Range:'bytes=2-4'});
    assert.equal(range.status,206); assert.deepEqual(range.body,Buffer.from([7,7,7]));
    assert.equal(range.headers['content-range'],`bytes 2-4/${8*1024*1024}`);
    assert.match(range.headers['cache-control'],/private.*immutable/);
    const head = await open(remotes[0], url, 'HEAD');
    assert.equal(head.response.statusCode,200); assert.equal(head.response.headers['content-length'],String(8*1024*1024));
    head.response.resume();
    const badRange = await remotes[0].request(url, undefined, {Range:'bytes=99999999-'});
    assert.equal(badRange.status,416);
    const original = url.replace('/audio/','/original/');
    const ordinaryOriginal = await remotes[0].request(original);
    assert.equal(ordinaryOriginal.status,404); assert.equal(JSON.parse(ordinaryOriginal.body).code,'not_transcoded_track');
    assert.equal((await host.request(url)).status,403); assert.equal((await host.request(original)).status,403);
    for (let i=0;i<16;i++) {
      const client = remotes[Math.floor(i/3)];
      const stream = await open(client,url); assert.equal(stream.response.statusCode,200); held.push(stream);
      if(i===2) assert.equal((await remotes[0].request(url)).status,429,'one device has at most three live responses');
    }
    assert.equal((await remotes[6].request(url)).status,429,'sixteen live responses exhaust the shared budget');
    assert.equal((await remotes[6].request(original)).status,429,'original and audio share the same budget');
    assert.equal((await host.api('/api/state')).ear_monitor.listeners,6);
    assert.equal('ear_monitor' in await remotes[6].api('/api/state'),false);
    for(const stream of held) {stream.response.destroy();stream.request.destroy();} held.length=0;
    await waitFor(async()=> (await remotes[0].request(url,undefined,{Range:'bytes=0-0'})).status===206,'audio permits were not retired');
    const beforePermission = await host.api('/api/state');
    const disabled = await host.api('/api/ear-monitor/settings',{enabled:false});
    assert.equal(disabled.player_settings.ear_monitor_enabled,false); assert.equal(disabled.capabilities.ear_monitor,false);
    assert.equal(disabled.playback_generation,beforePermission.playback_generation);
    assert.equal(disabled.current_item.item_incarnation_id,beforePermission.current_item.item_incarnation_id);
    assert.equal(disabled.current_item.artifact_set_id,beforePermission.current_item.artifact_set_id);
    for(const route of ['/api/ear-monitor/clock','/api/ear-monitor/tracks',url,original]) {
      const denied=await remotes[0].request(route); assert.equal(denied.status,403);assert.equal(JSON.parse(denied.body).code,'ear_monitor_disabled');
    }
    const enabled = await host.api('/api/ear-monitor/settings',{enabled:true});
    assert.equal(enabled.capabilities.ear_monitor,true);
    assert.equal((await remotes[0].request('/api/ear-monitor/settings',{enabled:false})).status,403);
  } finally {
    for(const stream of held) {stream.response.destroy();stream.request.destroy();}
    await host.close();
  }
});

test('ear-monitor clock round trips share a monotonic origin for Host and LAN Remote', async t => {
  const directory = home(t);
  const host = await start(directory);
  try {
    const anonymous = new HttpClient(host.base);
    const denied = await anonymous.request('/api/ear-monitor/clock');
    assert.equal(denied.status, 403);
    const remote = new HttpClient(host.base);
    assert.equal((await remote.request('/remote')).status, 200);
    const snapshot = await host.api('/api/state');
    assert.equal(snapshot.capabilities.ear_monitor, true);
    let previous;
    for (let i = 0; i < 8; i++) {
      const client = i % 2 ? remote : host;
      const t0 = performance.now();
      const sample = await client.api('/api/ear-monitor/clock');
      const t1 = performance.now();
      assert.equal(typeof sample.host_mono_ms, 'number');
      assert.ok(Number.isFinite(sample.host_mono_ms) && sample.host_mono_ms >= 0);
      if (previous) {
        const elapsed = sample.host_mono_ms - previous.stamp;
        assert.ok(elapsed >= 0, 'shared Host/Remote clock never moves backward');
        assert.ok(elapsed >= t0 - previous.t1 - 1 && elapsed <= t1 - previous.t0 + 1,
          'Host clock interval lies within the measured request intervals');
      }
      previous = {t0, t1, stamp: sample.host_mono_ms};
    }
  } finally { await host.close(); }
});

test('real roster and fixed queue markers survive previous-session restart with fresh incarnations', { skip: process.platform !== 'linux' && 'local TLS fixture requires Linux native trust', timeout: 60000 }, async t => {
  const directory = home(t), data = path.join(directory, 'data'); mkdirSync(data);
  writeFileSync(path.join(data, '.bilikara-desktop-rust-preview'), 'desktop-rust-preview-v1\n');
  for (const [name, value] of Object.entries({ 'native-library-defaults.json': {schema_version: 1}, 'gatcha_uids.json': {schema_version: 2, uids: [], profiles: {}} })) writeFileSync(path.join(data, name), JSON.stringify(value));
  const videos = ['BV1xx411c7mD', 'BV1z84y1p7oS', 'BV1tPC2BEEjq', 'BV1uq4y1a7Zo'];
  const provider = await videoFixture(raw => {
    const route = new URL(raw, 'https://api.bilibili.com');
    if (route.pathname.endsWith('/nav')) return {code: 0, data: {wbi_img: {img_url: `https://example.invalid/${'a'.repeat(32)}.png`, sub_url: `https://example.invalid/${'b'.repeat(32)}.png`}}};
    const bvid = route.searchParams.get('bvid'); assert.ok(videos.includes(bvid));
    return {code: 0, data: {aid: 100 + videos.indexOf(bvid), bvid, title: bvid, owner: {mid: 42, name: 'Fixture'}, pages: [{page: 1, cid: 200 + videos.indexOf(bvid), duration: 90, part: 'on vocal'}]}};
  });
  const environment = {...isolatedEnvironment(directory), ...provider.environment, BILIKARA_CF_API_URL: '', BILIKARA_CATALOG_SHEETS_URL: ''};
  let host;
  try {
    host = await start(directory, environment);
    for (const name of ['A', 'B', 'C']) await host.api('/api/session-users/add', {name});
    for (const [index, name] of ['A', 'A', 'B', 'C'].entries()) await host.api('/api/playlist/add', {url: `https://www.bilibili.com/video/${videos[index]}`, requester_name: name});
    const initial = await host.api('/api/state');
    const a1 = initial.playlist.find(row => row.bvid === videos[1]), c1 = initial.playlist.find(row => row.bvid === videos[3]);
    await host.api('/api/playlist/move-next', {item_id: c1.id});
    await host.api('/api/playlist/reorder', {item_id: a1.id, index: 1, expected_queue_version: (await host.api('/api/state')).queue_version});
    await host.api('/api/session-users/reorder', {name: 'C', index: 0}); await host.api('/api/session-users/remove', {name: 'B'});
    const expected = await host.api('/api/state');
    assert.deepEqual(expected.session_users, ['C', 'A']);
    assert.deepEqual(expected.playlist.map(row => [row.bvid, row.requester_name, row.queue_slot_type]), [[videos[3], 'C', 'priority'], [videos[1], 'A', 'manual'], [videos[2], 'B', 'cycle']]);
    await host.close(); host = await start(directory, environment);
    assert.equal((await host.api('/api/state')).session_flags.startup_choice_pending, true);
    const restored = await host.api('/api/session/startup-choice', {choice: 'continue'});
    assert.equal(restored.session_flags.startup_choice_pending, false);
    assert.deepEqual(restored.session_users, expected.session_users);
    assert.equal(restored.current_item.id, expected.current_item.id);
    assert.notEqual(restored.current_item.item_incarnation_id, expected.current_item.item_incarnation_id);
    assert.deepEqual(restored.playlist.map(row => [row.id, row.requester_name, row.queue_slot_type]), expected.playlist.map(row => [row.id, row.requester_name, row.queue_slot_type]));
    for (const row of restored.playlist) assert.notEqual(row.item_incarnation_id, expected.playlist.find(old => old.id === row.id).item_incarnation_id);
  } finally { if (host) await host.close(); await provider.close(); }
});

function startWithTestCatalog(t, provider, worker) {
  const directory = home(t), data = path.join(directory, 'data'); mkdirSync(data);
  writeFileSync(path.join(data, '.bilikara-desktop-rust-preview'), 'desktop-rust-preview-v1\n');
  writeFileSync(path.join(data, 'gatcha_uids.json'), '{"schema_version":2,"uids":[],"profiles":{}}');
  writeFileSync(path.join(data, 'native-library-defaults.json'), '{"schema_version":1}');
  return start(directory, { ...isolatedEnvironment(directory), ...provider.environment, NO_PROXY: '127.0.0.1,localhost', no_proxy: '127.0.0.1,localhost', BILIKARA_CF_API_URL: worker.base, BILIKARA_CATALOG_SHEETS_URL: '' });
}

test('turning off catalog uploads prevents -404 cleanup without consuming the deletion window', {
  skip: process.platform !== 'linux' && 'local TLS fixture requires Linux native trust',
}, async t => {
  const missing = 'BV1xx411c7mJ';
  const provider = await videoFixture(raw => {
    const route = new URL(raw, 'https://api.bilibili.com');
    if (route.pathname.endsWith('/nav')) return { code: 0, data: { wbi_img: { img_url: `https://example.invalid/${'a'.repeat(32)}.png`, sub_url: `https://example.invalid/${'b'.repeat(32)}.png` } } };
    assert.equal(route.searchParams.get('bvid'), missing);
    return { code: -404, message: 'missing' };
  });
  const calls = [], worker = await localServer((request, body) => { calls.push([request.url, body]); return { data: { success: true } }; });
  let host;
  try {
    host = await startWithTestCatalog(t, provider, worker);
    await host.api('/api/session-users/add', { name: 'Fixture' });
    const body = { url: `https://www.bilibili.com/video/${missing}`, requester_name: 'Fixture' };
    const requestMissing = async () => {
      const response = await host.request('/api/playlist/add', body);
      assert.equal(response.status, 400);
      assert.equal(JSON.parse(response.body).error, '视频不存在或不可访问');
    };
    await host.api('/api/catalog/upload', { enabled: false });
    await requestMissing();
    assert.deepEqual(calls, [], 'a missing video must not write to the catalog while uploads are off');
    await host.api('/api/catalog/upload', { enabled: true });
    await requestMissing();
    await requestMissing();
    assert.deepEqual(calls, [['/delete-invalid', { bvid: missing }]]);
  } finally { if (host) await host.close(); await provider.close(); await worker.close(); }
});

test('real add rejects an invalid position without changing the queue or publishing metadata; accepted songs publish once checked', { skip: process.platform !== 'linux' && 'local TLS fixture requires Linux native trust' }, async t => {
  assert.ok(process.env.BILIKARA_TEST_LIBAV_COMPANION && existsSync(process.env.BILIKARA_TEST_LIBAV_COMPANION), 'required real native media companion is missing');
  let release, hold = false, duration = tooLongSeconds;
  const barrier = new Promise(resolve => { release = resolve; });
  const media = songMedia(() => hold ? barrier : undefined);
  // Every song differs in every public field, so no record can stand in for another.
  const songs = ['BV1xx411c7mD', 'BV1xx411c7mE', 'BV1xx411c7mF', 'BV1xx411c7mG', 'BV1xx411c7mH'], [short, ...positioned] = songs;
  const about = bvid => { const n = songs.indexOf(bvid); return { aid: 123 + n, title: `Position fixture ${n}`, pic: `https://i0.hdslb.com/bfs/fixture/${n}.jpg`, owner: { mid: 42 + n, name: `Fixture ${n}` } }; };
  const provider = await videoFixture(async (raw, headers) => {
    const route = new URL(raw, 'https://api.bilibili.com');
    if (route.pathname.endsWith('/nav')) return { code: 0, data: { wbi_img: { img_url: `https://example.invalid/${'a'.repeat(32)}.png`, sub_url: `https://example.invalid/${'b'.repeat(32)}.png` } } };
    return await media.respond(raw, headers) ?? { code: 0, data: { bvid: route.searchParams.get('bvid'), ...about(route.searchParams.get('bvid')), pages: [{ page: 1, cid: 456, duration, part: 'on vocal' }] } };
  });
  const calls = [], worker = await localServer((request, body) => { calls.push([request.url, body]); return { data: { success: true } }; });
  let host;
  try {
    host = await startWithTestCatalog(t, provider, worker);
    await host.api('/api/session-users/add', { name: 'Fixture' });
    const body = bvid => ({ url: `https://www.bilibili.com/video/${bvid}`, requester_name: 'Fixture' });
    const rejected = await host.request('/api/playlist/add', { ...body(short), position: 'bad' });
    assert.equal(rejected.status, 409); assert.equal(JSON.parse(rejected.body).code, 'invalid_position');
    const state = await host.api('/api/state'); assert.equal(state.current_item, null); assert.deepEqual(state.playlist, []); assert.deepEqual(calls, []);
    await host.api('/api/cache-policy', { max_cache_items: 5 });
    // Media shorter than its metadata fails the check: accepted, never published.
    await host.api('/api/playlist/add', body(short));
    const refused = await waitFor(async () => { const item = (await host.api('/api/state')).current_item; return item.cache_status === 'failed' && item; }, 'short media must fail its check');
    assert.equal(refused.cache_message, 'content_duration_mismatch');
    duration = checkedSeconds; hold = true; const downloads = media.requests;
    for (const [n, position] of [undefined, '', 'tail', 'next'].entries()) assert.equal((await host.request('/api/playlist/add', { ...body(positioned[n]), ...(position === undefined ? {} : { position }) })).status, 200);
    // Accepted and downloading, but not checked yet: nothing is published.
    await waitFor(() => media.requests > downloads, 'accepted songs must start to download');
    const accepted = await host.api('/api/state'); assert.equal(accepted.current_item.id, refused.id); assert.equal(accepted.playlist.length, 4);
    assert.ok(accepted.playlist.every(item => item.cache_status !== 'ready')); assert.deepEqual(calls, []);
    hold = false; release();
    await waitFor(async () => (await host.api('/api/state')).playlist.every(item => item.cache_status === 'ready'), 'accepted songs must pass the check');
    await waitFor(() => calls.length >= 4, 'accepted positions must publish exactly four records');
    await host.close(); host = undefined;
    // One request with one whole record for each checked song, none for the refused one.
    const sent = calls.toSorted(([, a], [, b]) => a.records[0].bvid < b.records[0].bvid ? -1 : 1);
    assert.deepEqual(sent, positioned.map(bvid => { const { title, pic, owner } = about(bvid); return ['/batch-add', { records: [
      { mid: String(owner.mid), bvid, title, url: `https://www.bilibili.com/video/${bvid}?p=1`, owner_name: owner.name, owner_url: `https://space.bilibili.com/${owner.mid}`, cover_url: pic }] }]; }));
  } finally { release(); if (host) await host.close(); await provider.close(); await worker.close(); }
});

test('real Host font failure preserves readiness/CSV, recovers image export, and shares prewarm', async t => {
  const directory = home(t), assets = path.join(directory, 'static'); cpSync(path.join(root, 'static'), assets, { recursive: true });
  const font = path.join(assets, 'fonts/SourceHanSans-VF.ttf'); writeFileSync(font, 'invalid-font-fixture');
  let host = await start(directory, undefined, assets);
  try {
    assert.equal((await host.api('/api/state')).cache_policy.download_source, 'native');
    const csv = await host.request('/api/playlist/export?format=csv&source=history&page_size=50'); assert.equal(csv.status, 200); assert.ok(csv.body.length);
    assert.equal((await host.request('/api/playlist/export?format=image&source=history&page_size=50')).status, 503);
    cpSync(path.join(root, 'static/fonts/SourceHanSans-VF.ttf'), font);
    assert.deepEqual((await host.request('/api/playlist/export?format=image&source=history&page_size=50')).body.subarray(0, 8), png);
  } finally { await host.close(); }
  host = await start(directory);
  try { assert.deepEqual((await host.request('/api/playlist/export?format=image&source=history&page_size=50')).body.subarray(0, 8), png); } finally { await host.close(); }
});

test('native tool probe does not hold readiness/diagnostics; selection and restart validate once', async t => {
  const directory = home(t), tool = path.join(directory, `aria2c${suffix}`);
  const compiled = await runNative('rustc', ['--edition=2024', '--target', nativeTarget(), path.join(root, 'tests/fixtures/startup_aria2.rs'), '-o', tool]); assert.equal(compiled.status, 0, compiled.stderr);
  const env = { ...isolatedEnvironment(directory), ARIA2C_PATH: tool }; let host = await start(directory, env);
  try {
    assert.equal((await host.api('/api/state')).cache_policy.download_source, 'native');
    await waitFor(() => existsSync(path.join(directory, 'calls')), 'actual tool probe was not started', 3000);
    assert.ok('markdown' in await host.api('/api/diagnostics/markdown', {})); writeFileSync(path.join(directory, 'release'), '');
    assert.equal((await host.api('/api/cache-downloader/status', { download_source: 'downkyi' })).ready, true);
    await host.api('/api/cache-policy', { download_source: 'downkyi' }); assert.equal((await host.api('/api/state')).cache_policy.download_source, 'downkyi');
    assert.deepEqual(readFileSync(path.join(directory, 'calls'), 'utf8').trim().split('\n'), ['--version', '--help=#all']);
  } finally { writeFileSync(path.join(directory, 'release'), ''); await host.close(); }
  host = await start(directory, env);
  try { const policy = (await host.api('/api/state')).cache_policy; assert.equal(policy.download_source, 'downkyi'); assert.equal(policy.enabled, true); assert.deepEqual(readFileSync(path.join(directory, 'calls'), 'utf8').trim().split('\n'), ['--version', '--help=#all', '--version', '--help=#all']); } finally { await host.close(); }
});

test('Linux native Host shutdown and forced death retire an active supervised tool', {
  skip: process.platform !== 'linux' && 'Linux parent-death protection; Windows Job acceptance is separate', timeout: 60000,
}, async t => {
  for (const signal of [null, 'SIGTERM', 'SIGKILL']) {
    const directory = home(t), tool = path.join(directory, 'aria2c');
    const compiled = await runNative('rustc', ['--edition=2024', '--target', nativeTarget(), path.join(root, 'tests/fixtures/startup_aria2.rs'), '-o', tool]);
    assert.equal(compiled.status, 0, compiled.stderr);
    const host = await start(directory, {...isolatedEnvironment(directory), ARIA2C_PATH: tool});
    let pid;
    try {
      pid = await waitFor(() => {
        const file = path.join(directory, 'probe.pid');
        if (!existsSync(file)) return undefined;
        const value = Number(readFileSync(file, 'utf8'));return Number.isInteger(value) && value > 1 ? value : undefined;
      }, 'actual supervised tool did not start', 5000);
      assert.equal(readlinkSync(`/proc/${pid}/exe`), tool);
      if (signal) {
        // Kill only the Host PID: test helpers must not clean the tool for it.
        host.process.kill(signal);
        const result = await host.finished;
        assert.deepEqual(result, signal === 'SIGKILL' ? {status:null,signal} : {status:0,signal:null});
      } else await host.close();
      await waitFor(() => !existsSync(`/proc/${pid}/exe`), `tool survived Host ${signal || 'shutdown'}`, 3000);
    } finally {
      host.kill();await host.finished;
      // Bounded cleanup if a future regression leaves the fixture orphaned.
      try { if (pid && readlinkSync(`/proc/${pid}/exe`) === tool) process.kill(pid, 'SIGKILL'); }
      catch (error) { if (!['ENOENT','ESRCH'].includes(error.code)) throw error; }
    }
  }
});

test('real administration rejects unauthorized/invalid writes, isolates Remote and supervises monthly jobs', async t => {
  const calls = []; let hold = false, entered = false, release;
  const barrier = new Promise(resolve => { release = resolve; });
  const worker = await localServer(async (request, body) => {
    calls.push([request.url, body, request.headers.authorization]);
    if (request.method === 'GET') { assert.ok(request.url.startsWith('/export?')); assert.equal(request.headers.authorization, 'Bearer fixture-admin'); if (hold) { entered = true; await barrier; } return { data: [] }; }
    if (request.url === '/admin/verify') return { data: { verified: body.BILIKARA_ADMIN_SECRET === 'fixture-admin' } };
    if (request.url === '/admin/review/approve') return { data: { success: true, approved_bvids: body.bvids } };
    if (request.url === '/admin/blacklist/list' && body.query === 'reject-fixture') return { status: 403, data: { error: 'forbidden' } };
    return { data: { success: true, items: [], deleted: true, instance_id: 'fixture-tagger' } };
  });
  const directory = home(t), data = path.join(directory, 'data'); mkdirSync(data);
  writeFileSync(path.join(data, '.bilikara-desktop-rust-preview'), 'desktop-rust-preview-v1\n'); writeFileSync(path.join(data, 'gatcha_uids.json'), '{"schema_version":2,"uids":[],"profiles":{}}'); writeFileSync(path.join(data, 'native-library-defaults.json'), '{"schema_version":1}');
  const env = { ...isolatedEnvironment(directory), BILIKARA_CF_API_URL: worker.base, BILIKARA_CATALOG_SHEETS_URL: '' };
  let host;
  try {
    host = await start(directory, env); const snapshot = await host.api('/api/state'); assert.ok(snapshot.capabilities.catalog_write && snapshot.capabilities.maintenance);
    const secret = { BILIKARA_ADMIN_SECRET: 'fixture-admin' };
    for (const body of [{}, { BILIKARA_ADMIN_SECRET: 'wrong' }]) await assert.rejects(host.api('/api/admin-blacklist/list', body), { status: 403 });
    assert.ok(!calls.some(([route]) => route === '/admin/blacklist/list')); assert.equal((await host.api('/api/bilikara-secret/verify', secret)).verified, true);
    for (const bvids of [[], ['invalid']]) await assert.rejects(host.api('/api/admin-review/approve', { ...secret, bvids }), { status: 400 });
    assert.ok(!calls.some(([route]) => route === '/admin/review/approve'));
    const approved = await host.api('/api/admin-review/approve', { ...secret, bvids: ['BV1tPC2BEEjq'] }); assert.deepEqual(approved.approved_bvids, ['BV1tPC2BEEjq']); assert.equal(approved.approved, 1);
    for (const [route, fields] of [['admin-review/pending', {}], ['admin-review/reject', { bvid: 'BV1tPC2BEEjq' }], ['admin-blacklist/list', {}], ['admin-blacklist/restore', { bvid: 'BV1tPC2BEEjq' }], ['admin-tags/reset', { bvid: 'BV1tPC2BEEjq' }], ['admin-video/delete', { bvid: 'BV1tPC2BEEjq' }], ['admin-video/delete-mid', { mid: '123' }]]) await host.api(`/api/${route}`, { ...secret, ...fields });
    assert.equal((await host.request('/api/admin-maintenance/trigger', { ...secret, job: 'tagger-yomi' })).status, 202);
    await assert.rejects(host.api('/api/admin-blacklist/list', { ...secret, query: 'reject-fixture' }), { status: 403 });
    const remote = new HttpClient(host.base); assert.equal((await remote.request(snapshot.remote_access.local_url)).status, 200); assert.equal((await remote.request('/api/admin-blacklist/list', secret)).status, 403);
    hold = true; const response = await host.request('/api/admin-maintenance/trigger', { ...secret, job: 'monthly-d1-refresh' }); assert.equal(response.status, 202); assert.equal(JSON.parse(response.body).data.runner, 'local');
    await waitFor(() => entered, 'monthly job did not reach the local Worker', 5000);
    await assert.rejects(host.api('/api/admin-maintenance/trigger', { ...secret, job: 'monthly-d1-refresh' }), { status: 409 }); release();
    const log = path.join(data, 'logs/monthly-d1-refresh.log'); await waitFor(() => existsSync(log) && readFileSync(log, 'utf8').includes('"completed"'), 'monthly job did not complete', 5000); assert.ok(!readFileSync(log, 'utf8').includes('fixture-admin'));
    await host.api('/api/admin-maintenance/trigger', { ...secret, job: 'monthly-d1-refresh' }); assert.ok(calls.some(([route, , auth]) => route === '/admin/jobs/tagger-yomi' && auth === 'Bearer fixture-admin'));
  } finally { release(); if (host) await host.close(); await worker.close(); }
});

test('v1 storage/preferences migrate losslessly; Host/Remote paginated exports and identity survive restart', { timeout: 120000 }, async t => {
  const directory = home(t), data = path.join(directory, 'data'); mkdirSync(data);
  const entry = { key: 'song', item_id: 'song', display_title: '【卡拉OK】Song - P2', title: 'Song', part_title: 'P2', original_url: '', resolved_url: '', bvid: 'BV1xx411c7mD', aid: 1, cid: 2, page: 2, played_at: 1, owner_name: 'Fixture owner' };
  const preferences = Object.fromEntries(Array.from({ length: 300 }, (_, i) => [`user:User-${i}`, { uid_weight: i % 100 }])); preferences['user:Large'] = { excluded_uids: Array.from({ length: 20000 }, (_, i) => String(10000000 + i)) };
  const seed = { session_started_at: 1, session_played_file: 'played.json', updated_at: 1, session_played: Array.from({ length: 51 }, (_, i) => ({ ...entry, key: `song-${i}` })), history: Array.from({ length: 10001 }, (_, i) => ({ ...Object.fromEntries(['display_title', 'title', 'part_title', 'original_url', 'resolved_url', 'owner_name'].map(k => [k, entry[k]])), key: `history-${i}`, requested_at: 1 })), gatcha_pool_preferences: preferences };
  const original = Buffer.from(JSON.stringify({ schema_version: 1, state: seed })), legacyPool = Buffer.from('{"uid_weight":17,"excluded_uids":["42"]}'); writeFileSync(path.join(data, 'host-state.json'), original); writeFileSync(path.join(data, 'gatcha_pool_config.json'), legacyPool);
  const reservation = net.createServer(); await new Promise(resolve => reservation.listen(0, '127.0.0.1', resolve)); const port = reservation.address().port; await new Promise(resolve => reservation.close(resolve));
  // The selected loopback must actually exist on the executing OS. macOS does
  // not configure 127.0.0.2 by default; the reservation uses 127.0.0.1 too.
  const env = { ...isolatedEnvironment(directory), BILIKARA_HOST: '127.0.0.1', BILIKARA_PORT: String(port), BILIKARA_MAX_CACHE_ITEMS: '5', BB_DOWN_PATH: path.join(directory, 'missing-bbdown') };
  const launch = () => RunningHost.start(executable, directory, ['--data-dir', data, '--static-dir', path.join(root, 'static')], env);
  let host = await launch(), remote = new HttpClient(host.base), epoch, remoteToken;
  try {
    await remote.request('/remote'); remoteToken = [...remote.cookies.values()][0]; epoch = (await host.api('/api/state')).state_epoch; assert.ok(epoch); assert.equal(new URL(host.base).hostname, env.BILIKARA_HOST); assert.ok(host.base.endsWith(`:${port}`)); assert.equal((await host.api('/api/state')).cache_policy.max_cache_items, 5); assert.equal((await host.api('/api/gatcha/pool-config')).uid_weight, 17);
    await host.api('/api/session/startup-choice', { choice: 'continue' }); assert.equal((await remote.api('/api/remote-identity/register', { name: 'Migration singer' })).name, 'Migration singer'); await host.api('/api/cache-policy', { max_cache_items: 2 });
    for (const source of ['yt-dlp', 'ytdlp']) { const status = await host.api('/api/cache-downloader/status', { download_source: source }); assert.equal(status.enabled, false); assert.equal(status.state, 'disabled'); await assert.rejects(host.api('/api/cache-policy', { download_source: source }), error => error.status === 501 && error.data.code === 'cache_source_unavailable'); }
    for (const client of [host, remote]) for (const [size, mime, extension] of [[100, 'image/png', 'png'], [50, 'application/zip', 'zip']]) { const response = await client.request(`/api/playlist/export?format=image&source=played&page_size=${size}`); assert.equal(response.status, 200); assert.equal(response.headers['content-type'], mime); assert.match(response.headers['content-disposition'], new RegExp(`bilikara-played-\\d{8}-\\d{6}\\.${extension}"$`)); if (extension === 'png') assert.deepEqual(response.body.subarray(0, 8), png); else { const entries = zipEntries(response.body); assert.equal(entries.size, 2); for (const [name, bytes] of entries) { assert.ok(name.endsWith('.png')); assert.deepEqual(bytes.subarray(0, 8), png); } } }
    const rows = csvRows((await host.request('/api/playlist/export?format=csv&source=history')).body); assert.equal(rows.length, 10002); assert.ok(rows[0].includes('播放时间')); assert.ok(rows[1].includes(entry.display_title));
  } finally { await host.close(); }
  assert.deepEqual(readFileSync(path.join(data, 'host-state.v1.backup.json')), original); assert.deepEqual(readFileSync(path.join(data, 'gatcha_pool_config.legacy.backup.json')), legacyPool);
  const manifest = JSON.parse(readFileSync(path.join(data, 'host-state.json'))); assert.equal(manifest.schema_version, 3); const migrated = JSON.parse(Buffer.concat(manifest.records.gatcha_pool_preferences.map(name => readFileSync(path.join(data, 'host-records', name)))));
  for (const [key, value] of Object.entries(preferences)) assert.deepEqual(migrated[key], value); assert.equal(migrated[':default'].uid_weight, 17);
  function privateFiles(directory) { for (const entry of readdirSync(directory, { withFileTypes: true })) { const file = path.join(directory, entry.name); if (entry.isDirectory()) privateFiles(file); else if (entry.isFile()) assert.ok(!readFileSync(file).includes(Buffer.from(remoteToken)), 'Remote token persisted'); } } privateFiles(data);
  host = await launch(); remote.base = host.base;
  try { assert.notEqual((await host.api('/api/state')).state_epoch, epoch); assert.equal((await host.api('/api/state')).cache_policy.max_cache_items, 2); assert.equal((await host.api('/api/gatcha/pool-config')).uid_weight, 17); await remote.request('/remote'); assert.equal((await remote.api('/api/remote-identity')).name, 'Migration singer'); } finally { await host.close(); }
});

test('R7 actual Host and LAN Remote reject stale queue mutations and atomically promote after delete', async t => {
  const directory=home(t);writeR7Seed(directory);const host=await start(directory);
  try {
    await host.api('/api/session/startup-choice',{choice:'continue'});
    const initial=await host.api('/api/state');
    const remote=new HttpClient(host.base);await remote.request('/remote');
    await remote.api('/api/remote-identity/register',{name:'A',claim:true});
    const topped=await remote.api('/api/playlist/move-next',{item_id:'C1',expected_queue_version:initial.queue_version});
    assert.deepEqual(topped.playlist.map(i=>i.id),['C1','B1','A1','B2','C2','A2']);
    for(const client of [host,remote])for(const [route,body] of [
      ['/api/playlist/move-next',{item_id:'B2'}],['/api/playlist/remove',{item_id:'B1'}],
      ['/api/playlist/play-now',{item_id:'B1'}],['/api/playlist/resort',{}],
      ['/api/playlist/reorder',{item_id:'B1',index:3}],
      ['/api/player/next',{playback_generation:topped.playback_generation}],
    ]) {
      const response=await client.request(route,{...body,expected_queue_version:initial.queue_version});
      const data=JSON.parse(response.body);assert.equal(response.status,409,route);assert.equal(data.code,'queue_changed');
      assert.equal(data.data.queue_version,topped.queue_version);assert.deepEqual(data.data.playlist.map(i=>i.id),topped.playlist.map(i=>i.id));
    }
    const next=await host.api('/api/player/next',{playback_generation:topped.playback_generation,expected_queue_version:topped.queue_version});
    assert.equal(next.current_item.id,'C1');assert.deepEqual(next.playlist.map(i=>i.id),['B1','A1','B2','C2','A2']);
    await host.api('/api/player/av-delay-action',{type:'adjust',delta_ms:150});
    const removed=await remote.api('/api/playlist/remove',{item_id:'C1',expected_queue_version:next.queue_version});
    assert.equal(removed.player_settings.av_offset_ms,0);
    assert.equal(removed.current_item.id,'B1');assert.deepEqual(removed.playlist.map(i=>i.id),['A1','B2','C2','A2']);
    const diagnostics=await host.api('/api/diagnostics/native');
    assert.ok(diagnostics.queue_departures.some(e=>e.item_id==='A0'&&e.reason==='skipped_unstarted'&&e.actor_channel==='host'));
    assert.ok(diagnostics.queue_departures.some(e=>e.item_id==='C1'&&e.operation==='explicit_delete'&&e.actor_channel==='lan_remote'));
    const exported=await host.request('/api/diagnostics/package',{});assert.equal(exported.status,200);
    const runtime=JSON.parse(zipEntries(exported.body).get('runtime-state.json'));
    assert.ok(runtime.diagnostics.queue_departures.some(e=>e.item_id==='C1'&&e.operation==='explicit_delete'));

    const denied=await remote.request('/api/diagnostics/native');assert.equal(denied.status,501);assert.equal(denied.body.includes(Buffer.from('queue_departures')),false);
    assert.equal('queue_departures' in await remote.api('/api/state'),false);
  } finally {await host.close();}
});
