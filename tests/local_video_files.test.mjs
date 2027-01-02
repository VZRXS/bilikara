// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import '../static/local-video-files.js';
import '../static/local-videos.js';
globalThis.window = globalThis;
await import('../static/local-video-playback.js');
delete globalThis.window;

const files = globalThis.BilikaraLocalVideoFiles;
const fixture = name => JSON.parse(readFileSync(new URL('./fixtures/local_videos/' + name + '.json', import.meta.url), 'utf8'));
const events = fixture('events');
function file(name = 'Test.mkv', folder = 'private/动漫') {
  const result = new File(['123456789'], name);
  Object.defineProperty(result, 'webkitRelativePath', {value:folder + '/' + name});
  return result;
}

test('private search folds width, case and multiple terms, and never exports paths or raw file names', async () => {
  const calls = [];
  const library = files.library(async (action, data) => {
    calls.push({action, data});
    return {device_id:'phone', file_id:data.file_id};
  });
  await library.add([file('ＴｅＳＴ.mkv'), file('.hidden'), file('ignored', 'private/.system')], true);
  assert.equal(library.count, 1);
  assert.equal(library.sharing, false);
  const [entry] = library.search('动漫  TEST');
  assert.equal(entry.title, 'ＴｅＳＴ');
  assert.equal(library.search('test missing').length, 0);
  assert.equal(library.lookup(entry.file_id), undefined);
  assert.equal(calls.length, 0);
  await library.share(true);
  assert.equal(library.lookup(entry.file_id), entry);
  const keys = ['file_id', 'size', 'title'];
  assert.deepEqual(Object.keys(calls[0].data.items[0]).sort(), keys);
  const ref = await library.register(entry);
  assert.deepEqual(ref, {device_id:'phone', file_id:entry.file_id});
  assert.deepEqual(Object.keys(calls[1].data).sort(), keys);
  await library.share(false);
  assert.equal(library.lookup(entry.file_id), entry);
  assert.deepEqual(calls[2].data.items, []);
  library.release(entry.file_id);
  assert.equal(library.lookup(entry.file_id), undefined);
  assert.doesNotMatch(JSON.stringify(calls), /private|动漫|mkv|webkitRelativePath/);
  await library.remove(library.folders()[0].id);
  assert.equal(library.count, 0);
  assert.throws(() => files.describe(file('bad/path.mp4')), {code:'file_gone'});
});

test('sharing batches by UTF-8 bytes, commits atomically and enforces the 20,000 file limit', async () => {
  const calls = [];
  const library = files.library(async (_action, data) => {
    assert.ok(Buffer.byteLength(JSON.stringify(data)) < 65536);
    calls.push(data);
    if (data.final) throw new Error('disconnect');
  });
  await library.add(Array.from({length:630}, (_, i) => file('动画'.repeat(16) + i + '.mp4')), false);
  await assert.rejects(library.share(true), /disconnect/);
  assert.equal(library.sharing, false);
  assert.ok(calls.length > 1);
  let offset = 0;
  for (const part of calls) {
    assert.equal(part.offset, offset);
    assert.equal(part.catalog_id, calls[0].catalog_id);
    offset += part.items.length;
    assert.equal(part.final, offset === 630);
  }
  assert.equal(offset, 630);
  assert.equal(library.lookup(calls[0].items[0].file_id), undefined);
  await assert.rejects(library.add(Array(20001).fill(file()), false), {code:'too_many_files'});
  assert.equal(library.count, 630);
});

function harness(extra = {}) {
  const stops = [], writes = [], paints = [], failed = [], reads = [], released = [];
  const source = file();
  const entry = files.describe(source);
  source.arrayBuffer = () => assert.fail('whole file read');
  source.slice = (from, to) => {
    reads.push([from, to]);
    return Blob.prototype.slice.call(source, from, to);
  };
  const sender = files.sender({
    lookup:id => id === 'upload' ? entry : null,
    send:async (params, bytes) => writes.push([params.offset, Buffer.from(bytes).toString()]),
    paint:event => paints.push(event?.phase), release:id => released.push(id),
    stop:async body => stops.push(body), failed:code => failed.push(code), ...extra,
  });
  return {...sender, stops, writes, paints, failed, reads, released};
}

test('orders are serial, duplicate frames are inert and a reconnect resumes at the requested offset', async () => {
  const client = harness();
  await client.receive(events[0]);
  await client.receive(events[1]);
  await client.receive(events[2]);
  await client.receive(events[1]);
  assert.deepEqual(client.reads, [[0, 3]]);
  await Promise.all([client.receive(events[3]), client.receive(events[4])]);
  assert.deepEqual(client.reads, [[0, 3], [3, 6], [6, 9]]);
  assert.deepEqual(client.writes, [[0, '123'], [3, '456'], [6, '789']]);
  await client.receive(events[5]);
  await client.receive(events[6]);
  assert.deepEqual(client.released, ['upload']);
  assert.deepEqual(client.paints, ['waiting', 'block', 'slowed', 'block', 'block', undefined]);
  assert.deepEqual(client.stops, []);
});

test('a missing or changed file and an invalid range send no bytes', async () => {
  for (const [change, reason] of [[{file_id:'gone'}, 'file_gone'], [{offset:-1}, 'invalid_block'],
    [{length:0}, 'invalid_block'], [{length:1048577}, 'invalid_block'], [{offset:7}, 'invalid_block']]) {
    const client = harness();
    await client.receive({...events[1], ...change});
    assert.deepEqual(client.stops, [{transfer_id:'tx1', reason}]);
    assert.deepEqual(client.reads, []);
    assert.deepEqual(client.writes, []);
  }
  const client = harness({lookup:() => ({file:{slice() { throw new Error('gone'); }}, size:9})});
  await client.receive(events[1]);
  assert.equal(client.stops[0].reason, 'file_gone');
  assert.deepEqual(client.writes, []);
});

test('cancelling aborts the active request and invalidates already queued work', async () => {
  let ready;
  const started = new Promise(resolve => { ready = resolve; });
  const client = harness({send:(_params, _bytes, signal) => new Promise((resolve, reject) => {
    signal.addEventListener('abort', () => reject(new Error('abort')), {once:true});
    ready();
  })});
  const first = client.receive(events[1]);
  await started;
  const second = client.receive(events[3]);
  await client.cancel();
  await Promise.all([first, second, client.receive(events[4])]);
  assert.deepEqual(client.reads, [[0, 3]]);
  assert.deepEqual(client.stops, [{transfer_id:'tx1', reason:'cancelled'}]);
  assert.deepEqual(client.failed, []);
});

test('a refused block stops the attempt, a lost receipt waits for a new order', async () => {
  const client = harness({send:async () => { throw Object.assign(new Error(), {status:409}); }});
  await client.receive(events[1]);
  await client.receive(events[3]);
  assert.deepEqual(client.failed, ['block_refused']);
  assert.deepEqual(client.reads, [[0, 3]]);
  const lost = harness({send:async () => { throw new Error('offline'); }});
  await lost.receive(events[3]);
  assert.deepEqual(lost.paints, ['block', 'waiting']);
  assert.deepEqual(lost.reads, [[3, 6]]);
  await lost.receive({...events[3], seq:12});
  assert.deepEqual(lost.reads, [[3, 6], [3, 6]]);
});

test('reselection needs the advertised song and byte length', async () => {
  const messages = [], order = events.at(-1);
  const library = files.library(async (action, data) => messages.push({action, data}));
  await assert.rejects(library.resume(order, file('Another.mkv')), {code:'wrong_file'});
  await assert.rejects(library.resume(order, new File(['123'], 'Test.mkv')), {code:'wrong_file'});
  assert.deepEqual(messages, []);
  await library.resume(order, file());
  assert.equal(library.lookup(order.file_id).size, 9);
  assert.deepEqual(messages, [{action:'resume', data:{file_id:'upload', title:'Test', size:9, transfer_id:'tx2'}}]);
});

test('an ordered share survives withdrawal, but only its suffix survives a page refresh', async t => {
  const storage = new Map();
  const original = Object.getOwnPropertyDescriptor(globalThis, 'sessionStorage');
  Object.defineProperty(globalThis, 'sessionStorage', {configurable:true, value:{
    setItem:(key, value) => storage.set(key, value), getItem:key => storage.get(key), removeItem:key => storage.delete(key),
  }});
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'sessionStorage', original);
    else delete globalThis.sessionStorage;
  });
  const library = files.library(async () => {}, 'room');
  await library.add([file()], true);
  await library.share(true);
  const [entry] = library.search('test');
  const order = {...events.at(-1), file_id:entry.file_id};
  library.retain(order.file_id);
  await library.share(false);
  assert.equal(library.lookup(order.file_id), entry);
  assert.doesNotMatch([...storage.values()].join(''), /Test|private|动漫/);
  const fresh = files.library(async () => {}, 'room');
  assert.equal(fresh.count, 0);
  assert.equal(fresh.lookup(order.file_id), undefined);
  await assert.rejects(fresh.resume(order, file('Test.mp4')), {code:'wrong_file'});
  await fresh.resume(order, file());
  fresh.release(order.file_id);
  assert.equal(storage.size, 0);
  library.clear();
  assert.equal(library.lookup(order.file_id), undefined);
  assert.equal(library.count, 0);
});

test('snapshot status codes have distinct translations on both pages and never on the public Remote', () => {
  const catalog = JSON.parse(readFileSync(new URL('../static/i18n.json', import.meta.url), 'utf8')).languages;
  const {playlist} = fixture('snapshot').data;
  for (const lang of ['zh', 'en', 'ja']) {
    const t = (key, values) => catalog[lang][key].replace('{device}', values?.device);
    for (const detail of ['damaged','decoder','read_timeout','writing']) {
      const item = {cache_status:'failed', local_video:{detail, reason:'offline'}};
      assert.equal(globalThis.BilikaraLocalVideos.status(item,t), t('localVideo.reason.' + detail));
    }
    const lines = playlist.map(item => globalThis.BilikaraLocalVideos.status(item, t));
    assert.equal(new Set(lines).size, playlist.length);
    assert.ok(lines.every(line => line && !line.includes('undefined')));
    assert.ok(lines.slice(0,5).every(line => line.includes('小明的手机')));
  }
  assert.equal(globalThis.BilikaraLocalVideos.status(fixture('public').data.playlist[0]), '');
  assert.equal(globalThis.BilikaraLocalVideos.status({...playlist[0], cache_status:'ready'}), '');
});
