import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync, readdirSync, statSync,
  existsSync, renameSync, linkSync, symlinkSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { createHash } from 'node:crypto';
import { coverPng } from './local_video_cover_support.mjs';
import { root } from './desktop_construction_support.mjs';
import { buildNativeHost } from './native_runtime_artifacts.mjs';
import { RunningHost, HttpClient, isolatedEnvironment, waitFor, removeAfterHosts } from './native_host_support.mjs';
import { addFolder, edit, encode, folders, offer, removeFolder, requestSong, scanned, search, share, shell, shellHeader,
  shellPath, updateFolders, videos } from './local_video_host_support.mjs';
import { zipEntries } from './native_export_support.mjs';
import { writeR7Seed } from './queue_r7_support.mjs';

const executable = process.env.BILIKARA_TEST_NATIVE_PACKAGE || process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
assert.ok(path.isAbsolute(executable) && existsSync(executable), 'declared native Host must exist');
// Text is no video. Without the split component nobody can tell.
const refusedText = row => row.supported !== true && row.duration === undefined;
const rejected = (operation, code, status) => assert.rejects(operation,
  error => (!status || error.status === status) && error.data?.code === code && error.data.error === code);
// The Host's own guard refuses a page before any of these routes, in words for people.
const guarded = operation => assert.rejects(operation,
  error => error.status === 403 && error.data?.code === 'forbidden');
const marker = 'ROOT_PRIVATE_7170', title = 'FILE_PRIVATE_9081', folder = 'SUB_PRIVATE_9819';
const marks = [marker, title, folder, 'MEDIA_TAG_5089'];
function fixture(t) {
  const home = mkdtempSync(path.join(realpathSync.native(tmpdir()), 'local-video-fixture-'));
  removeAfterHosts(t, home);
  const data = path.join(home, 'data'), source = path.join(home, marker), child = path.join(source, folder);
  mkdirSync(data); mkdirSync(child, { recursive: true });
  writeFileSync(path.join(data, '.bilikara-desktop-rust-preview'), 'desktop-rust-preview-v1\n');
  for (const [name, value] of Object.entries({
    'native-library-defaults.json': { schema_version: 1 },
    'gatcha_uids.json': { schema_version: 2, uids: [], profiles: {} },
    'gatcha_cache.json': { schema_version: 3, uids: {}, profiles: {} },
    'gatcha_favlist.json': { schema_version: 2, folders: [], items: [] },
  })) writeFileSync(path.join(data, name), JSON.stringify(value));
  const song = path.join(child, title + ' 春空🎤.mp4');
  writeFileSync(song, 'synthetic MEDIA_TAG_5089');
  const locators = [source, child, song].map(encode);
  const errors = [];
  async function start({withoutCompanion = false} = {}) {
    const environment = isolatedEnvironment(home);
    if (withoutCompanion) delete environment.BILIKARA_LIBAV_COMPANION;
    const host = await RunningHost.start(executable, home,
      ['--headless', '--port', '0', '--data-dir', data, '--static-dir', path.join(root, 'static')],
      environment);
    host.process.stderr.on('data', chunk => errors.push(chunk));
    t.after(() => {
      for (const mark of [...marks, ...locators]) {
        assert.equal(host.outputContains(mark), false, 'private video data in Host output');
      }
    });
    return host;
  }
  return { home, data, source, child, song, start, errors, locators };
}

function inventory(directory) {
  function measure(name) {
    const file = path.join(directory, name), stat = statSync(file, { bigint: true });
    return { name, mode: stat.mode, mtime: stat.mtimeNs, ino: stat.ino, dev: stat.dev,
      bytes: stat.isFile() ? createHash('sha256').update(readFileSync(file)).digest('hex') : null };
  }
  return ['', ...readdirSync(directory, { recursive: true }).sort()].map(measure);
}

function redacted(content, extra = []) {
  const text = Buffer.isBuffer(content) ? content.toString() : JSON.stringify(content);
  for (const secret of [...marks, ...extra]) {
    assert.ok(!text.includes(secret), 'private video data in output');
    if (Buffer.isBuffer(content)) assert.ok(!content.includes(Buffer.from(secret, 'utf16le')));
  }
}

async function event(client) {
  const response = await fetch(client.base + '/api/events', {
    headers: { Cookie: [...client.cookies].map(([k, v]) => k + '=' + v).join('; ') },
    signal: AbortSignal.timeout(10000),
  });
  assert.equal(response.status, 200);
  const reader = response.body.getReader(), decoder = new TextDecoder();
  try {
    let text = '';
    while (!/data:.*\n\n/.test(text)) {
      const { done, value } = await reader.read();
      assert.equal(done, false);
      text += decoder.decode(value, { stream: true }).replaceAll('\r', '');
    }
    return text;
  } finally { await reader.cancel(); }
}

test('only a folder that the Host adds enables storage, and the shell route does nothing else', async t => {
  const { data, source, song, start } = fixture(t);
  writeFileSync(path.join(source, 'skip.txt'), 'no video');
  const host = await start();
  const before = inventory(source);
  const table = path.join(data, 'local-videos.json');
  const checkpoint = path.join(data, 'host-state.json');
  const schema = () => existsSync(checkpoint) ? JSON.parse(readFileSync(checkpoint)).schema_version : null;
  const previous = schema();
  assert.equal((await folders(host)).sharing, true);
  const body = { op: 'offer', kind: 'folder', path: encode(source) };
  await rejected(host.api(shellPath, body), 'host_only');
  await rejected(host.api(shellPath, body, { ...shellHeader, 'X-Bilikara-Shutdown-Token': 'not-the-credential' }), 'host_only');
  for (const op of ['list', 'register', 'refresh', 'cancel', 'rename', 'remove', 'set_allow_lan', 'reset']) {
    await rejected(shell(host, op), 'invalid_request');
  }
  for (const old of ['query', 'add', 'covers/' + 'a'.repeat(32)]) {
    assert.equal((await host.request('/api/local-video/' + old, {})).status, 501);
  }
  await rejected(offer(host, 'folder', data), 'overlap');
  await rejected(offer(host, 'file', path.join(source, 'skip.txt')), 'invalid_file');
  await rejected(offer(host, 'file', path.join(source, 'MISSING_MARKER.mp4')), 'file_gone', 404);
  await share(host, false);
  await offer(host, 'folder', source);
  assert.equal(existsSync(table), true);
  assert.deepEqual(JSON.parse(readFileSync(table)).data.roots, []);
  assert.equal(schema(), previous);
  const id = await addFolder(host, source);
  assert.match(id, /^[0-9a-f]{32}$/);
  assert.ok([6, 7, 8].includes(schema()));
  const result = await scanned(host);
  assert.equal(result.folders[0].name, marker);
  assert.ok(!JSON.stringify(result).includes('local-video-fixture-'));
  assert.equal(result.count, 1);
  assert.equal(result.folders[0].state, 'ready');
  assert.equal(await addFolder(host, source), id);
  assert.equal((await folders(host)).folders.length, 1);
  assert.deepEqual(inventory(source), before);
  await host.close();
  const restored = await start();
  assert.equal((await scanned(restored)).sharing, false);
  const [record] = (await search(restored)).items;
  assert.ok(refusedText(record), 'plain text is not a playable video');
  assert.equal(record.title, path.basename(song, '.mp4'));
  assert.equal(record.folder, folder);
  assert.equal(record.cover, undefined);
  assert.ok(!JSON.stringify(record).includes(marker));
  assert.equal((await search(restored, title + ' ' + folder)).matched_count, 1);
  await removeFolder(restored, id);
  assert.equal((await search(restored)).matched_count, 0);
  await restored.close();
  assert.deepEqual(inventory(source), before);
});

test('direction controls leave only the text that is shown', async t => {
  const { source, start } = fixture(t);
  const selected = path.join(source, '鳥\u200f - \u202e空\u2066色\u2069.MP4');
  writeFileSync(selected, 'test');
  const host = await start();
  assert.equal((await offer(host, 'file', selected)).name, '鳥 - 空色.MP4');
  await addFolder(host, source);
  await scanned(host);
  const [item] = (await search(host, '空色')).items;
  assert.deepEqual([item.title, item.song, item.artist], ['鳥 - 空色', '空色', '鳥']);
  assert.equal(readFileSync(selected, 'utf8'), 'test');
});

test('a file hard-linked into managed data is refused before it can be added', async t => {
  const { home, data, start } = fixture(t);
  const host = await start();
  const alias = path.join(home, 'selected.mp4');
  const managed = path.join(data, 'cache', 'reserved.bin');
  writeFileSync(managed, 'synthetic original', {flag: 'wx'});
  linkSync(managed, alias);
  const checkpoint = path.join(data, 'host-state.json');
  const schema = () => existsSync(checkpoint) ? JSON.parse(readFileSync(checkpoint)).schema_version : null;
  const before = schema();
  try {
    await rejected(offer(host, 'file', alias), 'overlap');
    assert.equal(schema(), before);
    assert.equal(existsSync(path.join(data, 'local-videos.json')), false);
    assert.equal(readFileSync(alias, 'utf8'), 'synthetic original');
    assert.equal(statSync(managed).ino, statSync(alias).ino);
  } finally { await host.close(); }
});

test('upgrade refusal and a private table publication failure never add partial grants', async t => {
  const { home, data, source, song, start, errors } = fixture(t);
  const host = await start();
  const table = path.join(data, 'local-videos.json'), journal = path.join(data, 'host-state.upgrade');
  const before = inventory(source);
  // Simulate recovery pending after startup, then a sidecar which changed
  // after load. Neither failure may replace evidence or publish a job.
  writeFileSync(journal, marker, { flag: 'wx' });
  const single = async () => videos(host, 'register', { grant: (await offer(host, 'file', song)).grant });
  await rejected(single(), 'backend_failure', 500);
  assert.equal(readFileSync(journal, 'utf8'), marker);
  assert.equal(existsSync(table), false);
  renameSync(journal, path.join(home, 'retired-journal'));
  writeFileSync(table, marker, { flag: 'wx' });
  await rejected(addFolder(host, source), 'read_failed', 500);
  assert.equal(readFileSync(table, 'utf8'), marker);
  assert.deepEqual((await folders(host)).folders, []);
  assert.ok(!readdirSync(data).some(n => n.startsWith('local-video-index-') || n.startsWith('.local-videos-')));
  renameSync(table, path.join(home, 'retired-table'));
  assert.match((await single()).file_id, /^[0-9a-f]{32}$/);
  await addFolder(host, source);
  assert.equal((await scanned(host)).count, 1);
  await host.close();
  assert.deepEqual(inventory(source), before);
  redacted(Buffer.concat(errors));
});

test('a blocked checkpoint writer never registers a source or suggests an in-process retry', async t => {
  const { home, data, source, song, start, errors } = fixture(t);
  writeR7Seed(home);
  const checkpoint = path.join(data, 'host-state.json');
  const host = await start();
  const before = inventory(source);
  // Corrupt only this fixture's current manifest after the writer has opened.
  writeFileSync(checkpoint, marker);
  const { grant } = await offer(host, 'file', song);
  for (const attempt of [() => addFolder(host, source), () => videos(host, 'register', { grant })]) {
    await rejected(attempt(), 'storage_restart_required', 500);
    assert.deepEqual((await folders(host)).folders, []);
    assert.equal(existsSync(path.join(data, 'local-videos.json')), false);
    assert.equal(readFileSync(checkpoint, 'utf8'), marker);
  }
  await host.close();
  assert.equal(readFileSync(checkpoint, 'utf8'), marker);
  assert.deepEqual(inventory(source), before);
  redacted(Buffer.concat(errors));
});

test('LAN switch is distinct from authentication and private names stay out of public views', async t => {
  const { data, source, child, song, start, errors, locators } = fixture(t);
  // An empty file is never looked at, so the Remote keeps its row with and without the companion.
  writeFileSync(song, '');
  const check = content => redacted(content, locators);
  const host = await start(), remote = new HttpClient(host.base);
  await remote.request('/remote');
  const id = await addFolder(host, source);
  await waitFor(async () => (await folders(host)).count === 1, 'the name of the video did not appear');
  await rejected(videos(remote,'devices'),'forbidden',403);
  await rejected(host.api('/api/local-videos/search',undefined,
    {'X-Bilikara-Client':'native-internet:untrusted'}),'forbidden',403);
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  for (const client of [remote,host]) {
    const {devices,revision}=await videos(client,'devices');
    assert.deepEqual(devices,[{id:'host',name:'bilikara',kind:'computer',own:client === host,host:true,count:1}]);
    const page=await videos(client,'search?device_id=host&limit=96&offset=0');
    assert.equal(page.revision,revision);
    assert.equal(page.matched_count,1);
    const row=page.items[0];
    assert.equal(row.size,statSync(path.join(child,title + ' 春空🎤.mp4')).size);
    assert.equal(row.device.own,client === host);
    if (client === remote) {
      assert.deepEqual(Object.keys(row).sort(),['device','file_id','size','supported','title']);
      assert.equal((await videos(client,'search?q='+encodeURIComponent(folder))).matched_count,0);
    }
    await rejected(videos(client,'search?limit=97'),'invalid_file',422);
    await rejected(videos(client,'search?device_id=unknown'),'not_found',404);
  }

  // The LAN client shares the Host capability until the room opts out.
  const offered = async client => (await client.api('/api/state')).capabilities.local_videos;
  const capability = process.env.BILIKARA_TEST_LIBAV_COMPANION ? 1 : undefined;
  assert.deepEqual([await offered(host), await offered(remote)], [capability, capability]);
  const add = { local_video: { device_id: 'host', file_id: 'a'.repeat(32) }, position: 'tail', allow_repeat: false };
  for (const body of [{ ...add, path: marker }, { ...add, requester_name: 'a'.repeat(4096) }]) {
    await rejected(host.api('/api/playlist/add', body), 'invalid_request', 400);
  }
  await rejected(host.api('/api/playlist/add', { ...add, requester_name: 'Alice' }), 'not_found', 404);
  await rejected(remote.api(shellPath, { op: 'retire_offers' }), 'host_only');
  await guarded(folders(remote));
  for (const action of ['add', 'remove', 'update', 'settings']) {
    const fields = { add: { grant: 'unknown' }, remove: { folder_id: id }, settings: { sharing: true } }[action];
    await guarded(videos(remote, action, { expected_revision: 1, ...fields }));
  }
  const [item] = (await search(remote)).items;
  assert.equal((await search(remote, marker)).matched_count, 0);
  await rejected(remote.api('/api/local-videos/search', undefined,
    { 'X-Bilikara-Client': 'native-internet:untrusted' }), 'forbidden');
  await share(host, false);
  assert.equal(await offered(remote), undefined);
  assert.equal(await offered(host), capability);
  await rejected(search(remote), 'lan_disabled', 403);
  await rejected(videos(remote,'devices'), 'lan_disabled', 403);
  await rejected(search(new HttpClient(host.base)), 'forbidden', 403);
  assert.equal((await search(host)).matched_count, 1);
  await share(host, true);
  assert.equal((await search(remote)).items[0].file_id, item.file_id);
  // A folder that is added itself must disappear from both the searched
  // text and the rows, even for the owner.
  assert.equal((await search(host, folder)).matched_count, 1);
  await addFolder(host, child);
  await waitFor(async () => (await folders(host)).count === 2, 'the second folder was not read');
  assert.deepEqual((await folders(host)).folders.map(row => row.name), [marker, folder]);
  for (const client of [host, remote]) {
    assert.equal((await search(client, folder)).matched_count, 0);
    const result = await search(client);
    assert.ok(result.items.length > 0 && result.items.every(row => row.title === item.title));
    assert.ok(result.items.every(row => row.folder === undefined));
    assert.ok(!JSON.stringify(result).includes(folder));
    check(await client.api('/api/state'));
    check(await event(client));
    check(await event(client));
  }
  check(await host.api('/api/diagnostics/native'));
  check(await host.api('/api/diagnostics/markdown', {}));
  const zip = await host.request('/api/diagnostics/package', {});
  assert.equal(zip.status, 200);
  for (const [name, bytes] of zipEntries(zip.body)) { check(name); check(bytes); }
  check(readFileSync(path.join(data, 'host-state.json')));
  await host.close();
  check(Buffer.concat(errors));
  for (const log of readdirSync(path.join(data, 'logs'), { recursive: true })) {
    check(log);
    const file = path.join(data, 'logs', log);
    if (statSync(file).isFile()) check(readFileSync(file));
  }
});

test('LAN counts and pages only visible songs while the Host keeps missing files', async t => {
  const { source, song, home, start } = fixture(t);
  const held = path.join(home, 'held.mp4');
  writeFileSync(song, '');
  renameSync(song, held);
  for (const name of ['A', 'C']) writeFileSync(path.join(source, name + '.mp4'), 'fixture');
  const host = await start(), remote = new HttpClient(host.base);
  await remote.request('/remote');
  await remote.api('/api/remote-identity/register', { name:'Guest' });
  await addFolder(host, source);
  await scanned(host);
  for (const name of ['A', 'C']) renameSync(path.join(source, name + '.mp4'), path.join(home, name + '.mp4'));
  await updateFolders(host);
  // An empty file is never looked at, so both rows stay open.
  writeFileSync(path.join(source, 'B.mp4'), '');
  renameSync(held, song);
  await edit(host, 'update');
  await waitFor(async () => (await folders(host)).count === 4, 'candidate names did not appear');
  const all = await search(host);
  assert.equal(all.matched_count, 4);
  const page = offset => search(remote, '', { offset, limit: 1 });
  const first = await page(0), last = await page(1);
  assert.equal(first.matched_count, 2);
  assert.equal(first.next_offset, 1);
  assert.equal(first.items[0].title, 'B');
  assert.equal(first.items[0].supported, null);
  assert.equal(last.matched_count, 2);
  assert.equal(last.next_offset, null);
  assert.equal(last.items[0].title, path.basename(song, '.mp4'));
  assert.equal((await search(remote, 'C')).matched_count, 0);
  await host.close();
});

const coverPath = id => '/api/local-videos/covers/' + id;
async function cover(client, id, method = 'GET') {
  const response = await fetch(client.base + coverPath(id), {method,
    headers: {Cookie: [...client.cookies].map(([k, v]) => k + '=' + v).join('; ')},
    signal: AbortSignal.timeout(12000)});
  const bytes = Buffer.from(await response.arrayBuffer());
  redacted(bytes);
  if (response.ok) {
    assert.equal(response.headers.get('content-type'), 'image/jpeg');
    assert.match(response.headers.get('cache-control'), /no-store/);
    const length = Number(response.headers.get('content-length'));
    assert.ok(length > 0 && length <= 24 * 1024);
    assert.equal(bytes.length, method === 'HEAD' ? 0 : length);
    if (method === 'GET') assert.equal(bytes.readUInt16BE(0), 0xffd8);
  }
  return {status: response.status, bytes};
}

test('a re-encoded cover is served only to a client that sees its row, even by known ID', async t => {
  const {source, song, start, data} = fixture(t);
  const side = song.slice(0, -4) + '.PnG';
  writeFileSync(side, coverPng(16));
  const before = inventory(source);
  const host = await start(), remote = new HttpClient(host.base);
  await remote.request('/remote');
  await remote.api('/api/remote-identity/register', { name:'Guest' });
  const id = await addFolder(host, source);
  await scanned(host);
  const [row] = (await search(host)).items;
  assert.ok(refusedText(row));
  assert.match(row.cover, /^[a-f0-9]{32}$/);
  assert.notEqual(row.cover, row.file_id);
  assert.equal((await cover(host, row.cover)).status, 200);
  assert.equal((await cover(host, row.cover, 'HEAD')).status, 200);
  // A video that nobody can play is listed in the LAN; one that was never looked at is not.
  const known = row.supported === false;
  assert.equal((await search(remote)).matched_count, known ? 1 : 0);
  assert.equal((await cover(remote, row.cover)).status, known ? 200 : 404);
  assert.equal((await cover(remote, row.cover, 'HEAD')).status, known ? 200 : 404);
  assert.equal((await cover(new HttpClient(host.base), row.cover)).status, 403);
  assert.equal((await cover(host, row.file_id)).status, 404);
  assert.equal((await host.request(coverPath(row.cover), undefined,
    {'X-Bilikara-Client':'native-internet:untrusted'})).status, 403);
  assert.equal((await host.request(coverPath(row.cover), {})).status, 422);
  for (const invalid of ['wrong', row.cover + '?size=2', '%2e%2e%2fprivate', row.cover + '/small']) {
    assert.equal((await cover(host, invalid)).status, 422);
  }
  assert.deepEqual(inventory(source), before);
  writeFileSync(side, coverPng(80));
  await updateFolders(host);
  const [fresh] = (await search(host)).items;
  assert.notEqual(fresh.cover, row.cover);
  assert.deepEqual(fresh, {...row, cover:fresh.cover});
  assert.equal((await cover(host, row.cover)).status, 404);
  const current = await cover(host, fresh.cover);
  assert.equal(current.status, 200);
  const directory = path.join(data, 'local-video-covers');
  const cached = path.join(directory, readdirSync(directory).find(name => name.startsWith(fresh.cover)));
  await removeFolder(host, id);
  assert.equal((await cover(host, fresh.cover)).status, 404);
  await waitFor(() => !readdirSync(directory).some(name => name.endsWith('.jpg')), 'derived covers survived revocation');
  assert.deepEqual(readFileSync(side), coverPng(80));
  await host.close();

  // Reproduce a shutdown after revocation was saved but before the last
  // sweep ran. No source remains to trigger a scan on the next launch.
  writeFileSync(cached, current.bytes);
  const restarted = await start();
  assert.equal((await cover(restarted, fresh.cover)).status, 404);
  await waitFor(() => !existsSync(cached), 'last orphan survived restart');
  await restarted.close();
});

test('desktop metadata survives restarts and a failed image read rebuilds just that cover', async t => {
  const {source, song, start, data} = fixture(t);
  writeFileSync(song.slice(0, -4) + '.png', coverPng(16));
  writeFileSync(path.join(source, 'second.mp4'), 'second');
  writeFileSync(path.join(source, 'second.png'), coverPng(48));
  const originals = inventory(source);
  const host = await start();
  const id = await addFolder(host, source);
  await scanned(host);
  const {items: rows} = await search(host);
  assert.equal(rows.length, 2);
  const [first, second] = rows;
  const before = await cover(host, first.cover);
  assert.equal(before.status, 200);
  await host.close();
  const dir = path.join(data, 'local-video-covers');
  const extras = ['.DS_Store', 'desktop.ini', 'Thumbs.db', 'sync.dat'];
  for (const name of extras) writeFileSync(path.join(dir, name), name);
  const restarted = await start();
  assert.deepEqual((await search(restarted)).items, rows);
  assert.equal((await cover(restarted, second.cover)).status, 200);
  const cached = path.join(dir, readdirSync(dir).find(name => name.startsWith(first.cover)));
  // Filesystems without a creation timestamp may not provide a proof.
  const [{index_id}] = JSON.parse(readFileSync(path.join(data, 'local-videos.json'))).data.roots;
  const {entries} = JSON.parse(readFileSync(path.join(data, 'local-video-index-' + index_id + '.json'))).data;
  const {owner} = entries.find(entry => entry.cover.image.id === first.cover).cover;
  if (owner !== undefined) assert.match(owner, /^[0-9a-f]{32}$/);
  const incomplete = before.bytes.subarray(0, 14);
  writeFileSync(cached, incomplete);
  assert.equal((await cover(restarted, first.cover)).status, 404);
  await updateFolders(restarted);
  const [rebuilt, untouched] = (await search(restarted)).items;
  assert.equal(typeof rebuilt.cover, 'string');
  assert.notEqual(rebuilt.cover, first.cover);
  assert.deepEqual(rebuilt, {...first, cover:rebuilt.cover});
  assert.deepEqual(untouched, second);
  assert.deepEqual((await cover(restarted, rebuilt.cover)).bytes, before.bytes);
  assert.equal((await cover(restarted, first.cover)).status, 404);
  assert.equal(existsSync(cached), owner === undefined);
  await removeFolder(restarted, id);
  await waitFor(() => readdirSync(dir).filter(name => name.endsWith('.jpg')).length === (owner ? 0 : 1),
    'the last source should release every owned JPEG');
  if (!owner) assert.deepEqual(readFileSync(cached), incomplete);
  for (const name of extras) assert.equal(readFileSync(path.join(dir, name), 'utf8'), name);
  assert.deepEqual(inventory(source), originals);
  await restarted.close();
});

// Opt in with the companion and the fresh synthetic fixture_local_video set.
if (process.env.BILIKARA_TEST_LOCAL_VIDEO) test('real local probes, thumbnail sessions and restart', async t => {
  const {source, song, start} = fixture(t);
  const sample = name => readFileSync(path.join(process.env.BILIKARA_TEST_LOCAL_VIDEO, name));
  writeFileSync(song, sample('handler.mp4'));
  for (const name of ['middle.mkv', 'black-middle.mp4', 'vfr.mkv', 'rotated.mp4', 'unsupported.mp4']) {
    writeFileSync(path.join(source, name), sample(name));
  }
  const before = inventory(source);
  const first = await start();
  await addFolder(first, source);
  await waitFor(async () => (await folders(first)).count === 6, 'candidate names did not appear');
  const pending = (await search(first)).items;
  assert.ok(pending.every(row => row.supported === null && row.cover === undefined));
  await first.close();
  const host = await start(), remote = new HttpClient(host.base);
  await remote.request('/remote');
  await remote.api('/api/remote-identity/register', { name:'Guest' });
  const all = await waitFor(async () => {
    const {items} = await search(host);
    return items.every(row => row.supported !== null) && items;
  }, 'the videos were not looked at', 30000);
  assert.deepEqual(all.map(row => row.file_id), pending.map(row => row.file_id));
  assert.equal(all.find(row => row.title === 'unsupported').reason, 'unsupported');
  const owner = await videos(host, 'search?device_id=host');
  const shared = await videos(remote, 'search?device_id=host');
  assert.equal(shared.matched_count, 6);
  assert.equal(owner.matched_count, 6);
  for (const row of shared.items) {
    const original = owner.items.find(value => value.file_id === row.file_id);
    const {title, size, file_id, supported} = original;
    const expected = {title, size, file_id, supported,
      device:{id:'host', kind:'computer', name:'bilikara', own:false, host:true}};
    if (original.cover) expected.cover = original.cover;
    if (original.hint) expected.hint = original.hint === 'device' ? 'host' : original.hint;
    if (title === 'unsupported') {
      assert.equal(supported, false);
      expected.reason = 'unsupported';
    } else {
      assert.equal(supported, true);
      assert.ok(original.duration > 0 && original.audio_tracks >= 1);
    }
    assert.deepEqual(row, expected);
  }
  const items = (await search(remote)).items.filter(row => row.supported);
  assert.equal(items.length, 5);
  assert.ok(items.every(row => row.duration === undefined && row.cover));
  for (const {cover:picture} of items) {
    const {status, bytes} = await cover(remote, picture);
    assert.equal(status, 200);
    assert.equal((await cover(remote, picture, 'HEAD')).status, 200);
    assert.ok(!bytes.includes(Buffer.from('discard-this-tag')));
    assert.deepEqual((await cover(host, picture)).bytes, bytes);
  }
  await share(host, false);
  assert.equal((await cover(remote, items[0].cover)).status, 403);
  assert.equal((await cover(remote, items[0].cover, 'HEAD')).status, 403);
  assert.equal((await cover(host, items[0].cover)).status, 200);
  await host.close();
  const again = await start();
  assert.deepEqual((await search(again)).items, all);
  assert.deepEqual(inventory(source), before);
  await again.close();
});

if (process.env.BILIKARA_TEST_LOCAL_VIDEO) test('every shutdown retains accepted probes and JPEGs without waiting for the whole tree', async t => {
  const {data, source, song, start} = fixture(t);
  const sample = readFileSync(path.join(process.env.BILIKARA_TEST_LOCAL_VIDEO, 'handler.mp4'));
  writeFileSync(song, sample);
  for (let i = 1; i < 160; i++) writeFileSync(path.join(source, i + '.mp4'), sample);
  const ready = async host => {
    const rows = [];
    for (const offset of [0, 80]) rows.push(...(await search(host, '', {offset, limit:80})).items);
    return rows.filter(row => row.supported);
  };
  const saved = () => {
    const [{index_id}] = JSON.parse(readFileSync(path.join(data, 'local-videos.json'))).data.roots;
    const index = JSON.parse(readFileSync(path.join(data, 'local-video-index-' + index_id + '.json')));
    return index.data.entries.filter(entry => entry.cover?.image);
  };
  const initial = await start();
  await addFolder(initial, source);
  const first = await waitFor(async () => {
    const rows = await ready(initial);
    if (rows.length) return rows;
  }, 'first accepted batch', 30000);
  assert.ok(first.length < 160);
  await initial.close();
  const checkpoint = saved();
  assert.ok(checkpoint.length >= first.length && checkpoint.length < 160);
  const again = await start();
  const next = await waitFor(async () => {
    const rows = await ready(again);
    if (rows.length > checkpoint.length) return rows;
  }, 'next batch after restart', 30000);
  for (const row of first) assert.deepEqual(next.find(other => other.file_id === row.file_id), row);
  assert.equal((await cover(again, first[0].cover)).status, 200);
  await again.close();
  const second = saved();
  assert.ok(second.length >= next.length && second.length < 160);
  const last = await start();
  const complete = await waitFor(async () => {
    const rows = await ready(last);
    return rows.length === 160 && rows;
  }, 'the rest of the folder', 30000);
  for (const row of next) assert.deepEqual(complete.find(other => other.file_id === row.file_id), row);
  await last.close();
});

if (process.env.BILIKARA_TEST_LOCAL_VIDEO) test('HEVC covers, audio damage and thumbnail budgets leave playable rows visible on LAN', async t => {
  const {source, song, start} = fixture(t);
  writeFileSync(song, 'not a container');
  for (const [name, sample] of Object.entries({
    Camera: 'camera-hlg.mov', Eight: 'complete-8.mov', Ten: 'complete-10.mov',
    Wide: 'cover-budget-wide.mp4', Long: 'cover-budget-long-gop.mp4',
    Intact: 'intact-copy.mp4', Partial: 'damaged-copy.mp4',
  })) {
    writeFileSync(path.join(source, name + path.extname(sample)),
      readFileSync(path.join(process.env.BILIKARA_TEST_LOCAL_VIDEO, sample)));
  }
  const before = inventory(source);
  const host = await start(), remote = new HttpClient(host.base);
  await remote.request('/remote');
  await remote.api('/api/remote-identity/register', { name:'Guest' });
  await addFolder(host, source);
  await scanned(host);
  const playable = async () => (await search(remote)).items.filter(row => row.supported);
  const items = await playable();
  assert.equal(items.length, 7);
  assert.ok(items.every(row => row.duration === undefined && row.reason === undefined));
  const broken = (await search(host)).items.filter(row => !row.supported);
  assert.deepEqual(broken.map(row => [row.supported, row.reason, row.cover]), [[false, 'unsupported', undefined]]);
  for (const client of [host, remote]) {
    await rejected(requestSong(client, broken[0].file_id), 'unsupported', 422);
    assert.equal((await client.api('/api/state')).current_item, null);
  }
  const pictures = new Map();
  for (const row of items) {
    if (row.title === 'Wide') {
      assert.equal(row.cover, undefined);
      continue;
    }
    const image = await cover(remote, row.cover);
    assert.equal(image.status, 200, row.title);
    pictures.set(row.title, image.bytes);
  }
  assert.deepEqual([...pictures.keys()].sort(), ['Camera', 'Eight', 'Intact', 'Long', 'Partial', 'Ten']);
  // The decoder limit is reached before the red midpoint. Only the key
  // picture 15 seconds in is blue, so neither end can stand in for it.
  const long = pictures.get('Long'), size = long.indexOf(Buffer.from('ffc0', 'hex'));
  assert.deepEqual([long.readUInt16BE(size + 7), long.readUInt16BE(size + 5)], [96, 64]);
  const decoded = spawnSync('ffmpeg', ['-nostdin', '-loglevel', 'error', '-i', 'pipe:0',
    '-f', 'rawvideo', '-pix_fmt', 'rgb24', 'pipe:1'], {input: long, timeout: 30000, windowsHide: true});
  assert.ifError(decoded.error);
  assert.equal(decoded.status, 0, String(decoded.stderr));
  assert.equal(decoded.stdout.length, 96 * 64 * 3);
  const [r, g, b] = decoded.stdout.subarray((32 * 96 + 48) * 3);
  assert.ok(r < 25 && g < 25 && b > 220, `unexpected key picture ${r},${g},${b}`);
  // The two files have identical video. Only the first two audio tracks
  // have a damaged packet, with the third still available for playback.
  assert.deepEqual(pictures.get('Intact'), pictures.get('Partial'));
  await updateFolders(host);
  assert.deepEqual(await playable(), items);
  assert.deepEqual(inventory(source), before);
  await host.close();
});

if (process.env.BILIKARA_TEST_LOCAL_VIDEO && process.env.BILIKARA_TEST_LIBAV_COMPANION && !process.env.BILIKARA_TEST_NATIVE_PACKAGE) {
  test('restoring the companion keeps a valid sidecar and refreshes only missing video facts', async t => {
    const {source, song, start} = fixture(t);
    writeFileSync(song, readFileSync(path.join(process.env.BILIKARA_TEST_LOCAL_VIDEO, 'handler.mp4')));
    writeFileSync(song.replace(/\.mp4$/, '.png'), coverPng(120));
    const missing = await start({withoutCompanion: true});
    await addFolder(missing, source);
    await scanned(missing);
    const [before] = (await search(missing)).items;
    assert.equal(before.supported, null);
    const remote = new HttpClient(missing.base);
    await remote.request('/remote');
    await remote.api('/api/remote-identity/register', {name:'Alice'});
    const id = await requestSong(remote, before.file_id);
    const failed = await waitFor(async () => {
      const {current_item:item} = await missing.api('/api/state');
      return item?.id === id && item.cache_status === 'failed' && item;
    }, 'missing component did not reach the queue');
    assert.equal(failed.local_video.detail, 'missing_component');
    const original = await cover(missing, before.cover);
    assert.equal(original.status, 200);
    await missing.close();
    const recovered = await start();
    const after = await waitFor(async () => {
      const [row] = (await search(recovered)).items;
      return row.supported && row;
    }, 'the video was not looked at again', 30000);
    assert.equal(after.duration, 2.4);
    assert.equal(after.file_id, before.file_id);
    assert.equal(after.cover, before.cover);
    assert.deepEqual((await cover(recovered, after.cover)).bytes, original.bytes);
    await recovered.close();
  });
}

test('native file and directory symlinks cannot widen a selection or disguise an export target', async t => {
  const { source, song, home, start } = fixture(t);
  const elsewhere = path.join(home, 'outside');
  mkdirSync(elsewhere);
  const external = path.join(elsewhere, 'OUTSIDE_MARKER.mp4');
  writeFileSync(external, 'not in this grant');
  const redirected = path.join(source, 'linked.mp4');
  const sub = path.join(source, 'sub');
  const output = path.join(home, 'diagnostics.zip');
  try {
    symlinkSync(external, redirected, 'file');
    symlinkSync(elsewhere, sub, 'dir');
    symlinkSync(song, output, 'file');
  } catch (error) {
    if (process.platform === 'win32' && error.code === 'EPERM') {
      return t.skip('This Windows user cannot create symlinks. The junction test runs separately.');
    }
    throw error;
  }
  const host = await start();
  await rejected(offer(host, 'file', redirected), 'permission');
  await rejected(offer(host, 'folder', sub), 'permission');
  const id = await addFolder(host, source);
  assert.equal((await scanned(host)).count, 1);
  const original = (await search(host)).items[0];
  assert.equal((await search(host, 'OUTSIDE_MARKER')).matched_count, 0);
  await rejected(shell(host, 'check_save', { target: encode(output) }), 'overlap');
  const disconnected = path.join(home, 'disconnected');
  renameSync(source, disconnected);
  symlinkSync(elsewhere, source, 'dir');
  const reading = async () => { const [{ state, reason }] = (await updateFolders(host)).folders; return [state, reason]; };
  assert.deepEqual(await reading(), ['unreadable', 'permission']);
  assert.equal((await search(host, 'OUTSIDE_MARKER')).matched_count, 0);
  renameSync(source, path.join(home, 'denied-alias'));
  renameSync(disconnected, source);
  assert.equal(await addFolder(host, source), id);
  await waitFor(async () => (await folders(host)).folders[0].state === 'ready', 'the folder stayed unreadable');
  assert.equal((await search(host)).items[0].file_id, original.file_id);
  await host.close();
  assert.equal(readFileSync(external, 'utf8'), 'not in this grant');
  assert.equal(readFileSync(song, 'utf8'), 'synthetic MEDIA_TAG_5089');
});

test('refresh recovers the same grant after disconnection and rejects replacement directories', async t => {
  const { source, home, start } = fixture(t);
  const host = await start();
  const id = await addFolder(host, source);
  await scanned(host);
  const fileId = (await search(host)).items[0].file_id;
  const unreadable = async () => {
    const status = await waitFor(async () => {
      const status = await updateFolders(host);
      return status.folders[0].state === 'unreadable' && status;
    }, 'the folder stayed readable');
    assert.equal(status.folders[0].reason, 'unavailable');
  };
  const away = path.join(home, 'detached');
  renameSync(source, away);
  await unreadable();
  mkdirSync(source);
  await unreadable();
  const other = await addFolder(host, source);
  assert.notEqual(other, id);
  assert.equal((await folders(host)).folders.length, 2);
  await removeFolder(host, other);
  renameSync(source, path.join(home, 'unrelated'));
  renameSync(away, source);
  await edit(host, 'update');
  await waitFor(async () => (await folders(host)).folders[0].state === 'ready', 'the folder stayed unreadable');
  assert.equal((await folders(host)).folders[0].id, id);
  assert.equal((await search(host)).items[0].file_id, fileId);
  await host.close();
});

test('a growing file is retried by the Host without a manual refresh', async t => {
  const { source, song, start } = fixture(t);
  writeFileSync(song, '');
  const host = await start();
  await addFolder(host, source);
  assert.equal((await scanned(host)).folders[0].state, 'ready');
  assert.equal((await search(host)).items[0].size, 0);
  writeFileSync(song, 'completed synthetic video');
  const before = inventory(source), { size } = statSync(song);
  await waitFor(async () => (await search(host)).items[0].size === size,
    'no automatic retry after the file was completed', 30000);
  await host.close();
  assert.deepEqual(inventory(source), before);
});

test('a damaged primary falls back, repairs in the background and keeps sharing disabled', async t => {
  const { data, source, start, errors } = fixture(t);
  const host = await start();
  const folder_id = await addFolder(host, source);
  await scanned(host);
  const id = (await search(host)).items[0].file_id;
  await share(host, false);
  await host.close();
  const table = path.join(data, 'local-videos.json');
  writeFileSync(table, marker);
  const restored = await start();
  const status = await scanned(restored);
  assert.equal(status.notice, undefined);
  assert.equal(status.sharing, false);
  assert.equal(status.folders[0].id, folder_id);
  assert.equal((await search(restored)).items[0].file_id, id);
  // The repair moves the damaged table away before the new one takes its place.
  const saved = () => { try { return JSON.parse(readFileSync(table)); } catch { return null; } };
  await waitFor(saved, 'the damaged table was not repaired', 30000);
  assert.equal(saved().data.sharing, false);
  assert.ok(readdirSync(data).some(n => n.startsWith('local-videos-damaged-') && readFileSync(path.join(data,n),'utf8') === marker));
  await restored.close();
  redacted(Buffer.concat(errors));
});

test('a corrupt index is retired and automatically rebuilt using the previous file IDs', async t => {
  const {data, source, start} = fixture(t);
  const host = await start();
  const id = await addFolder(host, source);
  await scanned(host);
  const { file_id } = (await search(host)).items[0];
  // Only an older complete index can still tell the IDs.
  writeFileSync(path.join(source, 'second.mp4'), 'synthetic');
  await updateFolders(host);
  const before = inventory(source);
  await host.close();
  const key = () => JSON.parse(readFileSync(path.join(data, 'local-videos.json'))).data.roots[0].index_id;
  const broken = key();
  writeFileSync(path.join(data, 'local-video-index-' + broken + '.json'), marker);
  const reopened = await start();
  assert.equal((await folders(reopened)).folders[0].id, id);
  await waitFor(() => key() !== broken, 'the index was not rebuilt', 30000);
  assert.equal((await search(reopened, title)).items[0].file_id, file_id);
  assert.ok(readdirSync(data).some(n => n.startsWith('local-videos-damaged-') && n.includes(broken)));
  await reopened.close();
  assert.deepEqual(inventory(source), before);
});

test('two damaged tables are archived before automatically restarting empty with sharing off', async t => {
  const { data, source, song, start, errors } = fixture(t);
  const table = path.join(data, 'local-videos.json'), previous = path.join(data, 'local-videos.previous.json');
  const cache = path.join(data, 'cache'), media = path.join(data, 'media');
  const before = inventory(source);
  const initial = await start();
  const unguarded = await shell(initial, 'check_save', { target: encode(song) });
  assert.deepEqual(unguarded, { ok: true, guarded: false, identity: null });
  await addFolder(initial, source);
  await scanned(initial);
  await initial.close();
  for (const name of [table,previous]) writeFileSync(name, marker);
  renameSync(cache, media);
  writeFileSync(path.join(media, 'clip.mp4'), 'keep');
  const oldCache = inventory(media);
  for (let i = 0; i < 2; i++) {
    const damaged = await start();
    await damaged.api('/api/state');
    const status = await folders(damaged);
    assert.deepEqual([status.notice, status.sharing, status.folders], ['archived', false, []]);
    assert.equal((await search(damaged)).matched_count, 0);
    assert.deepEqual(await shell(damaged, 'check_save', { target: encode(song) }), unguarded);
    for (const name of [table,previous]) assert.equal(JSON.parse(readFileSync(name)).data.sharing,false);
    if (i) {
      await addFolder(damaged, source);
      assert.equal((await scanned(damaged)).count, 1);
    }
    await damaged.close();
    assert.deepEqual(inventory(media), oldCache);
  }
  assert.equal(readdirSync(data).filter(n => n.startsWith('local-videos-damaged-') && readFileSync(path.join(data,n),'utf8') === marker).length,2);
  assert.deepEqual(inventory(source), before);
  redacted(Buffer.concat(errors));
});

const unreadable = async host => {
  const [{ state, reason }] = (await folders(host)).folders;
  assert.deepEqual([state, reason], ['unreadable', 'unavailable']);
};

test('startup skips only the migration that would move a registered source', async t => {
  const { data, source, home, start } = fixture(t);
  const host = await start();
  const id = await addFolder(host, source);
  await scanned(host);
  await host.close();
  const cache = path.join(data, 'cache'), media = path.join(data, 'media');
  renameSync(cache, path.join(home, 'saved-cache'));
  renameSync(source, media);
  const before = inventory(media);
  const blocked = await start();
  await unreadable(blocked);
  await edit(blocked, 'update');
  await unreadable(blocked);
  await blocked.close();
  assert.deepEqual(inventory(media), before);
  const again = await start();
  await unreadable(again);
  await again.close();
  assert.deepEqual(inventory(media), before);
  renameSync(media, source);
  const recovered = await start();
  const [restored] = (await folders(recovered)).folders;
  assert.deepEqual([restored.id, restored.state], [id, 'ready']);
  await recovered.close();
});

test('with damaged registries startup reclaims only exact download and split attempts', async t => {
  const { data, source, start, errors } = fixture(t);
  const before = inventory(source);
  const host = await start();
  await addFolder(host, source);
  await scanned(host);
  await host.close();
  for (const table of ['local-videos.json', 'local-videos.previous.json']) {
    writeFileSync(path.join(data, table), marker);
  }
  const item = 'i-' + 'f'.repeat(32) + '-' + '1'.repeat(16);
  let seq = 0;
  function job(area, dir, names) {
    const group = path.join(data, 'cache', area, item,
      'a-' + 'b'.repeat(32) + '-' + (++seq).toString(16).padStart(16, '0'));
    mkdirSync(path.join(group, dir), { recursive: true });
    for (const name of names) writeFileSync(path.join(group, dir, name), 'synthetic');
    return group;
  }
  const split = '.video-' + 'ab'.repeat(16);
  const owned = [
    job('.staging', 'track-1-0', ['video-p2.mp4', '.video-p2.mp4.extracted.mp4']),
    job('.staging', 'track-2-6', ['.audio-p1.m4a.extracted.mp4']),
    job('.staging', split, ['video-p1.mp4', 'audio-p3.m4a']),
    job('.staging', 'complete', ['video-p1.mp4']),
    job('.retired', split, ['video-p1.mp4']),
  ];
  const preserved = [
    job('.staging', 'track-1-0', ['video-p2.mp4', 'original.extracted.mp4']),
    job('.staging', split, ['video-p2.mp4']),
    job('.retired', 'track-01-0', ['video-p1.mp4']),
  ].map(dir => [dir, inventory(dir)]);
  const recovering = await start();
  assert.equal((await folders(recovering)).notice, 'archived');
  await recovering.close();
  for (const group of owned) assert.equal(existsSync(group), false);
  for (const [group, contents] of preserved) assert.deepEqual(inventory(group), contents);
  assert.deepEqual(inventory(source), before);
  redacted(Buffer.concat(errors));
});

test('startup checks registered objects moved below existing cache jobs before recovery', async t => {
  const { data, source, song, start } = fixture(t);
  const host = await start();
  await addFolder(host, source);
  await scanned(host);
  await host.close();
  const ear = path.join(data, 'cache', '.ear', '0123456789abcdef0123456789abcdef');
  mkdirSync(path.dirname(ear), { recursive: true });
  renameSync(source, ear);
  const sibling = path.join(path.dirname(ear),'a'.repeat(32));
  mkdirSync(sibling);
  writeFileSync(path.join(sibling,'old.part'),'retired');
  const before = inventory(ear);
  const blocked = await start();
  await unreadable(blocked);
  await blocked.close();
  assert.equal(existsSync(sibling),false);
  assert.deepEqual(inventory(ear), before);
  renameSync(ear, source);
  mkdirSync(ear);
  const staged = path.join(ear, 'song.part');
  renameSync(song, staged);
  const selected = inventory(ear);
  const moved = await start();
  await unreadable(moved);
  await moved.close();
  assert.deepEqual(inventory(ear), selected);
  renameSync(staged, song);
  const restored = await start();
  assert.equal((await folders(restored)).folders[0].state, 'ready');
  await restored.close();
});

test('storage recovery keeps a source that was moved into an interrupted backup', async t => {
  const { data, source, start } = fixture(t);
  const host = await start();
  await addFolder(host, source);
  await scanned(host);
  await host.close();
  const name = `pre-stats-v3-${'a'.repeat(64)}-${'a'.repeat(64)}`;
  const copies = path.join(data, 'upgrade-backups');
  const stage = path.join(copies, `.${name}.staging`), owner = path.join(copies, `.${name}.owner`);
  mkdirSync(path.join(stage, 'host-records'), { recursive: true });
  writeFileSync(owner, `stats-upgrade-3 ${name} 7 staging 0`);
  const inside = path.join(stage, 'host-records', marker);
  renameSync(source, inside);
  const before = inventory(inside);
  const kept = await start();
  await unreadable(kept);
  await kept.close();
  assert.deepEqual(inventory(inside), before);
  assert.ok(existsSync(owner));
  renameSync(inside, source);
  const restored = await start();
  await restored.close();
  assert.equal(existsSync(stage), false);
  assert.equal(existsSync(owner), false);
  assert.deepEqual(inventory(source), before);
});

test('ending and removing seeded items, changing sessions and discarding backups leave originals intact', async t => {
  const { home, source, start } = fixture(t);
  writeR7Seed(home);
  const before = inventory(source);
  const unchanged = label => assert.deepEqual(inventory(source), before, label);
  const host = await start();
  const id = await addFolder(host, source);
  await scanned(host);
  const first = await host.api('/api/session/startup-choice', { choice: 'continue' });
  unchanged('continue session');
  const next = await host.api('/api/player/next', {
    playback_generation: first.playback_generation, expected_queue_version: first.queue_version,
  });
  assert.notEqual(next.current_item.id, first.current_item.id);
  unchanged('finish current');
  const removed = await host.api('/api/playlist/remove', {
    item_id: next.current_item.id, expected_queue_version: next.queue_version,
  });
  assert.notEqual(removed.current_item.id, next.current_item.id);
  unchanged('remove current');
  const waiting = removed.playlist[0].id;
  await host.api('/api/playlist/remove', {
    item_id: waiting, expected_queue_version: removed.queue_version,
  });
  unchanged('remove waiting');
  await host.close();
  unchanged('cancel outstanding work on shutdown');
  const restored = await start();
  const fresh = await restored.api('/api/session/startup-choice', { choice: 'new' });
  assert.equal(fresh.playlist.length, 0);
  unchanged('new session');
  await restored.api('/api/backup/discard', {});
  unchanged('discard backup');
  assert.equal((await folders(restored)).folders[0].id, id);
  await restored.close();
  unchanged('close');
});

test('cleanup and restart leave every original byte, time, mode, name and object intact', async t => {
  const { data, source, song, home, start } = fixture(t);
  const ear = '.ear/0123456789abcdef0123456789abcdef/song.part';
  const cast = '.cast/0123456789abcdef0123456789abcdef/song.part';
  const display = '.stats-song-display.json', temp = '.stats-song-display.tmp';
  const log = 'logs/native/old-song.log';
  function seed(dir, file) {
    const target = path.join(dir, file);
    mkdirSync(path.dirname(target), {recursive: true});
    writeFileSync(target, 'fixture', {flag: 'wx'});
  }
  for (const file of [ear, cast, display, temp, log, '.staging/attempt/part', 'artifacts/owned/original.mp4',
    '.retired/owned/file', 'upgrade-backups/stats.json', 'pending/source.part']) seed(source, file);
  const host = await start();
  const id = await addFolder(host, source);
  await scanned(host);
  const cache = path.join(data, 'cache');
  for (const file of [ear, cast, display, temp]) seed(cache, file);
  seed(data, log);
  const alias = path.join(home, 'export.csv');
  linkSync(song, alias);
  const before = inventory(source);
  const unchanged = label => assert.deepEqual(inventory(source), before, label);
  // Wait for the worker's own ten-second collection cycle. Checking only
  // after /cache/clear or process exit would also pass with a broken timer.
  await waitFor(() => !existsSync(path.join(cache, ear)), 'periodic ear collection', 30000);
  unchanged('periodic collection');
  assert.equal(existsSync(path.join(cache, cast)), true);
  seed(cache, ear);
  for (const target of [alias, song, path.join(source, 'diagnostics.zip')]) {
    await rejected(shell(host, 'check_save', { target: encode(target) }), 'overlap');
    unchanged('rejected save');
  }
  await shell(host, 'check_save', { target: encode(path.join(home, 'approved.txt')) });
  for (const route of ['/api/cache/clear', '/api/playlist/clear', '/api/history/clear',
    '/api/backup/discard', '/api/data/reset']) {
    const { queue_version } = await host.api('/api/state');
    await host.api(route, route === '/api/playlist/clear' ? { expected_queue_version: queue_version } : {});
    if (route === '/api/cache/clear') {
      for (const file of [ear, display, temp]) assert.equal(existsSync(path.join(cache, file)), false);
      assert.equal(existsSync(path.join(cache, cast)), true);
    }
    unchanged(route);
    assert.equal((await folders(host)).folders[0].id, id);
  }
  await edit(host, 'update');
  unchanged('update');
  await host.close();
  assert.equal(existsSync(path.join(data, log)), false);
  unchanged('shutdown');
  // A previous preview left a media cache requiring the startup migration.
  renameSync(path.join(data, 'cache'), path.join(data, 'media'));
  const restored = await start();
  assert.ok(existsSync(path.join(data, 'cache')));
  assert.equal(existsSync(path.join(cache, cast)), false);
  unchanged('startup migration');
  await removeFolder(restored, id);
  unchanged('revocation');
  await restored.close();
  unchanged('final cleanup');
});

test('folder edits bind a single picker offer, survive scans and refuse stale changes', async t => {
  const {data, source, song, start} = fixture(t);
  const host = await start();
  const change = (action, expected_revision, fields) => videos(host, action, { expected_revision, ...fields });
  const first = await videos(host, 'folders');
  assert.deepEqual(first.folders, []);
  assert.equal(first.sharing, true);
  assert.equal(first.updated_at, null);
  assert.ok(!('accept_transfers' in first));
  for (const action of ['share', 'resume', 'stop', 'block', 'register']) {
    await rejected(videos(host, action, {}), 'transfer_disabled', 403);
  }
  await rejected(change('settings',first.revision,{accept_transfers:true}), 'transfer_disabled',403);
  const file = await offer(host, 'file', song);
  assert.equal(file.size, statSync(song).size);
  await rejected(change('add',first.revision,{grant:file.grant}), 'invalid_file',422);
  const stale = await offer(host, 'folder', source);
  await shell(host,'retire_offers');
  await rejected(change('add',first.revision,{grant:stale.grant}), 'invalid_file',422);
  await rejected(offer(host,'folder',data),'overlap');
  const {grant,name} = await offer(host,'folder',source);
  assert.equal(name,marker);
  assert.equal(existsSync(path.join(data,'local-videos.json')),false);
  const add = () => change('add',first.revision,{grant});
  assert.deepEqual(await Promise.all([add(),add()]),[{},{}]);
  const added = await videos(host,'folders');
  assert.ok(added.revision > first.revision);
  assert.equal(added.folders.length,1);
  const folder_id=added.folders[0].id;
  await rejected(change('remove',first.revision,{folder_id}),'library_changed',409);
  await change('update',added.revision);
  await scanned(host);
  const listing = await videos(host,'folders');
  assert.equal(listing.revision,added.revision);
  assert.equal(listing.count,1);
  assert.ok(listing.updated_at > 0 && listing.updated_at === listing.folders[0].updated_at);
  assert.deepEqual(await add(),{});
  await change('settings',added.revision,{sharing:false});
  const changed=await videos(host,'folders');
  assert.equal(changed.sharing,false);
  assert.ok(changed.revision>added.revision);
  await change('remove',changed.revision,{folder_id});
  assert.deepEqual(await add(),{});
  assert.deepEqual((await videos(host,'folders')).folders,[]);
  assert.equal(existsSync(song),true);
  await host.close();
});

test('single-file exchange is idempotent, private and never queues by itself', async t => {
  const {song,source,start} = fixture(t);
  const host = await start(), remote = new HttpClient(host.base);
  await remote.request('/remote');
  await remote.api('/api/remote-identity/register',{name:'Guest'});
  const {grant} = await offer(host,'file',song);
  const register = () => videos(host,'register',{grant});
  await rejected(videos(remote,'register',{grant}), 'transfer_disabled',403);
  await rejected(videos(host,'register',{file_id:'private',title:'test',size:1}), 'transfer_disabled',403);
  const folder = await offer(host,'folder',source);
  await rejected(videos(host,'register',{grant:folder.grant}), 'invalid_file',422);
  const [first,again] = await Promise.all([register(),register()]);
  assert.deepEqual(first,again);
  assert.deepEqual(first,{device_id:'host',file_id:first.file_id});
  assert.match(first.file_id,/^[a-f0-9]{32}$/);
  assert.deepEqual((await videos(host,'folders')).folders,[]);
  for (const client of [host,remote]) {
    assert.equal((await videos(client,'search?limit=96')).matched_count,0);
    assert.equal((await videos(client,'devices')).devices[0].count,0);
    assert.equal((await client.api('/api/state')).current_item,null);
  }
  // Successful exchanges leave a replay receipt but free the picker slot.
  for (let i = 0; i < 16; ++i) {
    const next = await offer(host, 'file', song);
    assert.deepEqual(await videos(host, 'register', {grant:next.grant}), first);
  }
  assert.deepEqual(await register(), first);
  const request = {local_video:first,position:'tail',allow_repeat:false,requester_name:'Guest'};
  await rejected(remote.api('/api/playlist/add',request),'not_found',404);
  await shell(host,'retire_offers');
  await rejected(register(),'invalid_file',422);
  await rejected(host.api('/api/playlist/add',request),'not_found',404);
  await host.close();
  const reopened = await start();
  await reopened.api('/api/session/startup-choice', {choice:'continue'});
  await rejected(reopened.api('/api/playlist/add',request),'not_found',404);
  assert.equal(existsSync(song),true);
  await reopened.close();
});

if (process.env.BILIKARA_TEST_LOCAL_VIDEO && process.env.BILIKARA_TEST_LIBAV_COMPANION) {
  test('local covers follow the current search binding in HTTP and events without restarting playback', async t => {
    const {source, song, start, data} = fixture(t);
    writeFileSync(song, readFileSync(path.join(process.env.BILIKARA_TEST_LOCAL_VIDEO, 'handler.mp4')));
    const side = song.slice(0, -4) + '.png';
    writeFileSync(side, coverPng(16));
    const host = await start(), remote = new HttpClient(host.base), guest = new HttpClient(host.base);
    for (const client of [remote, guest]) await client.request('/remote');
    await remote.api('/api/remote-identity/register', {name:'Guest'});
    await addFolder(host, source);
    await scanned(host);
    const [row] = (await search(remote)).items;
    assert.match(row.cover, /^[a-f0-9]{32}$/);
    const id = await requestSong(remote, row.file_id);
    const state = () => host.api('/api/state');
    await waitFor(async () => (await state()).current_item.cache_status === 'ready', 'local preparation', 30000);
    const generation = (await state()).playback_generation;
    const check = async (client, expected) => {
      const view = await client.api('/api/state');
      assert.equal(view.current_item.id, id);
      assert.equal(view.playback_generation, generation);
      assert.equal(view.current_item.local_video?.cover, expected);
      const frame = await event(client);
      if (expected) assert.ok(frame.includes(expected));
      else assert.ok(!frame.includes(row.cover) && !frame.includes('"cover":'));
    };
    await check(host, row.cover);
    await check(remote, row.cover);
    await check(guest, undefined);
    writeFileSync(side, coverPng(80));
    await updateFolders(host);
    const [updated] = (await search(remote)).items;
    assert.match(updated.cover, /^[a-f0-9]{32}$/);
    assert.notEqual(updated.cover, row.cover);
    await check(remote, updated.cover);
    await check(guest, undefined);
    await share(host, false);
    await check(remote, undefined);
    await check(host, updated.cover);
    const checkpoint = readFileSync(path.join(data, 'host-state.json'), 'utf8');
    for (const ref of [row.cover, updated.cover]) assert.ok(!checkpoint.includes(ref));
    await host.close();
  });

  test('a queued single file stays private through preparation, retirement and restart', async t => {
    const {song, start, data} = fixture(t);
    const bytes = readFileSync(path.join(process.env.BILIKARA_TEST_LOCAL_VIDEO, 'handler.mp4'));
    writeFileSync(song, bytes);
    const host = await start(), remote = new HttpClient(host.base);
    await remote.request('/remote');
    await remote.api('/api/remote-identity/register', {name:'Guest'});
    const {grant} = await offer(host, 'file', song);
    const local_video = await videos(host, 'register', {grant});
    const body = {local_video, position:'tail', requester_name:'Guest', allow_repeat:false};
    const added = await host.api('/api/playlist/add', body);
    // The frame can already be ready by the time add wins the lock.
    const {cover:early, ...metadata} = added.current_item.local_video;
    assert.deepEqual(metadata, {size:bytes.length, transferring:false});
    await shell(host, 'retire_offers');
    await waitFor(async () => (await host.api('/api/state')).current_item.cache_status === 'ready',
      'private file preparation', 30000);
    const frame = await waitFor(async () => (await host.api('/api/state')).current_item.local_video.cover,
      'the registered file never received a frame cover', 30000);
    assert.match(frame, /^[a-f0-9]{32}$/);
    if (early !== undefined) assert.equal(early, frame);
    assert.equal((await cover(host, frame)).status, 200);
    assert.equal((await remote.api('/api/state')).current_item.local_video.cover, frame);
    assert.equal((await cover(remote, frame)).status, 200);
    assert.equal((await cover(new HttpClient(host.base), frame)).status, 403);
    assert.equal((await host.request(coverPath(frame), undefined,
      {'X-Bilikara-Client':'native-internet:untrusted'})).status, 403);
    await rejected(remote.api('/api/playlist/add', body), 'not_found', 404);
    assert.equal((await videos(remote, 'search')).matched_count, 0);
    assert.equal((await cover(remote, frame, 'HEAD')).status, 200);
    await share(host, false);
    assert.ok(!JSON.stringify(await remote.api('/api/state')).includes(frame));
    assert.equal((await cover(remote, frame)).status, 403);
    assert.equal((await cover(host, frame)).status, 200);
    await share(host, true);
    const again = await offer(host, 'file', song);
    assert.deepEqual(await videos(host, 'register', {grant:again.grant}), local_video);
    await shell(host, 'retire_offers');
    assert.equal((await remote.api('/api/state')).current_item.local_video.cover, frame);
    await host.close();
    assert.ok(!readFileSync(path.join(data, 'host-state.json'), 'utf8').includes(frame));

    const resumed = await start();
    const state = await resumed.api('/api/session/startup-choice', {choice:'continue'});
    assert.equal(state.current_item.id, added.current_item.id);
    assert.equal(state.current_item.local_video.size, bytes.length);
    assert.equal(state.current_item.local_video.cover, frame);
    assert.equal((await cover(resumed, frame)).status, 200);
    assert.equal((await videos(resumed, 'search')).matched_count, 0);
    const sources = () => JSON.parse(readFileSync(path.join(data, 'local-videos.json'), 'utf8')).data.roots;
    assert.equal(sources().length, 1);
    await resumed.close();

    // A missing derived file must be rebuilt even if there is no folder to scan.
    const directory = path.join(data, 'local-video-covers');
    const cached = readdirSync(directory).find(name => name.endsWith('.jpg') && name.includes(frame));
    renameSync(path.join(directory, cached), path.join(data, 'saved-frame.jpg'));
    const restored = await start();
    const continued = await restored.api('/api/session/startup-choice', {choice:'continue'});
    const rebuilt = await waitFor(async () => {
      const ref = (await restored.api('/api/state')).current_item.local_video.cover;
      return ref && ref !== frame && ref;
    }, 'the lost private cover was not rebuilt', 30000);
    assert.equal((await cover(restored, frame)).status, 404);
    assert.deepEqual((await cover(restored, rebuilt)).bytes, readFileSync(path.join(data, 'saved-frame.jpg')));
    await restored.api('/api/playlist/remove', {
      item_id:continued.current_item.id, expected_queue_version:continued.queue_version,
    });
    await waitFor(() => sources().length === 0, 'unused private file was not released');
    assert.equal((await cover(restored, rebuilt)).status, 404);
    await waitFor(() => !readdirSync(directory).some(name => name.endsWith('.jpg')),
      'private frame survived the last reference');
    await rejected(restored.api('/api/playlist/add', body), 'not_found', 404);
    assert.deepEqual(readFileSync(song), bytes);
    await restored.close();
  });
}
