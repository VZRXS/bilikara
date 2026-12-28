// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const read = file => readFileSync(new URL('../static/' + file, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const catalog = JSON.parse(read('i18n.json')).languages;
const BLOCKED = ['content_series', 'content_course', 'content_supporters', 'content_paid', 'content_vip', 'content_preview'];
const RETRYABLE = ['content_duration_mismatch', 'content_no_media', 'content_youtube_restricted'];
const VIDEO = 'https://www.bilibili.com/video/BV1xx411c7mD';

const SECRET = 'C:/private?token=FAKE';

function load(language = 'zh', userAgent = '', dom = {}, page = '') {
  const missing = [];
  const scope = vm.createContext({URL, Date, navigator: {userAgent}, state: {language, translations: {languages: catalog}}, document: {documentElement: {dataset: {}}, ...dom},
    t(key, values = {}) {
      let text = catalog[language][key];
      if (text === undefined) { missing.push(key); return key; }
      for (const [name, value] of Object.entries(values)) text = text.split(`{${name}}`).join(String(value));
      return text;
    }});
  scope.window = scope;
  if (existsSync(new URL('../static/content-notice.js', import.meta.url))) vm.runInContext(read('content-notice.js'), scope);
  vm.runInContext(read('part-selector.js'), scope);
  if (page) {
    const source = read(page);
    const start = source.indexOf('function localizedApiMessage(');
    assert.ok(start >= 0);
    scope.localizedBBDownLoginMessage = scope.localizedGatchaTaskMessage = raw => raw;
    scope.localizedCacheMessage = scope.BilikaraPartSelector.cacheMessage;
    vm.runInContext(source.slice(start, source.indexOf('\n}\n', start) + 3), scope);
  }
  assert.ok(scope.BilikaraContentNotice, 'static/content-notice.js publishes the shared notice');
  return {...scope.BilikaraContentNotice, missing, selector: scope.BilikaraPartSelector};
}

test('official links accept only the listed HTTPS pages', () => {
  const {officialUrl} = load();
  for (const url of [VIDEO, VIDEO + '?p=2', 'https://www.bilibili.com/video/av170001',
    'https://www.bilibili.com/bangumi/play/ep1', 'https://www.bilibili.com/bangumi/play/ss26801',
    'https://www.bilibili.com/cheese/play/ep790', 'https://www.youtube.com/watch?v=dQw4w9WgXcQ'])
    assert.equal(officialUrl(url), url);
  // Only the part and the video ID survive; everything else could track or mislead.
  for (const [url, kept] of [[VIDEO + '?spm_id_from=333&p=3&vd_source=FAKE#reply1', VIDEO + '?p=3'], [VIDEO + '?vd_source=FAKE', VIDEO], [VIDEO + '#t', VIDEO],
    [VIDEO + '?p=0', VIDEO], [VIDEO + '?p=2&p=3', VIDEO], [VIDEO + '?p=2x', VIDEO], ['https://www.bilibili.com/bangumi/play/ep1?from=FAKE', 'https://www.bilibili.com/bangumi/play/ep1'],
    ['https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=FAKE&t=5#x', 'https://www.youtube.com/watch?v=dQw4w9WgXcQ']]) assert.equal(officialUrl(url), kept);
  assert.equal(officialUrl('https://www.bilibili.com:443/video/av1'), 'https://www.bilibili.com/video/av1', 'the default port is not a separate address');
  for (const url of [undefined, null, 5, {}, '', 'content_paid', 'http://www.bilibili.com/video/av1',
    'javascript:alert(1)', 'intent://www.bilibili.com/video/av1', '//www.bilibili.com/video/av1',
    'https://user@www.bilibili.com/video/av1', 'https://user:pw@www.bilibili.com/video/av1', 'https://@www.bilibili.com/video/av1',
    'https://www.bilibili.com:8443/video/av1', 'https://bilibili.com/video/av1', 'https://m.bilibili.com/video/av1',
    'https://www.bilibili.com.evil.test/video/av1', 'https://evil.test/https://www.bilibili.com/video/av1',
    'https://www.bilibili.com@evil.test/video/av1', 'https://www.bilibili.com\\@evil.test/video/av1',
    'https://www.bilibili.com/', 'https://www.bilibili.com/video/', 'https://www.bilibili.com/read/cv1',
    'https://www.bilibili.com/video/../account/home', 'https://www.bilibili.com/video/%2e%2e/account/home',
    'https://www.bilibili.com/videos/av1', 'https://www.bilibili.com/bangumi/media/md1', ' ' + VIDEO, VIDEO + '\n',
    'https://www.youtube.com/', 'https://www.youtube.com/watch', 'https://www.youtube.com/watch?v=short',
    'https://www.youtube.com/watch?v=dQw4w9WgXcQ&v=aaaaaaaaaaa', 'https://www.youtube.com/redirect?q=https://evil.test&v=dQw4w9WgXcQ',
    'https://youtu.be/dQw4w9WgXcQ', 'https://music.youtube.com/watch?v=dQw4w9WgXcQ', VIDEO + '?x=' + 'a'.repeat(3000)])
    assert.equal(officialUrl(url), '', String(url));
});

test('every reason has its own wording in all three languages and never shows a code', () => {
  for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language), texts = {};
    for (const code of [...BLOCKED, ...RETRYABLE, 'content_check_timeout', 'content_future_reason']) {
      const text = notice.failure({code, error: code}).message;
      assert.ok(text && !/content_|contentGate/.test(text), `${language} ${code}: ${text}`);
      texts[code] = text;
    }
    assert.equal(new Set(['content_course', 'content_supporters', 'content_paid', 'content_vip'].map(code => texts[code])).size, 1);
    assert.equal(new Set(Object.values(texts)).size, 8);
    assert.ok(notice.failure({code: 'upload_disabled', error: '共享歌库上传已关闭'}).message.length > 5);
    assert.deepEqual(notice.missing, []);
  }
  const {failure} = load();
  for (const data of [{}, null, {code: 'queue_changed', error: '队列已更新'}, {error: 'content_paid is only text here'}])
    assert.equal(failure(data), null, 'other failures keep their own translation');
});

test('each rejected request keeps its own reason, tone and checked link', () => {
  const notice = load();
  const paid = notice.failure({code: 'content_paid', error: 'content_paid', official_url: VIDEO});
  const vip = notice.failure({code: 'content_vip', error: 'content_vip', official_url: VIDEO + '?p=2'});
  assert.equal(paid.message, vip.message, 'the same words');
  assert.deepEqual([paid.url, vip.url, paid.isError], [VIDEO, VIDEO + '?p=2', true], 'but separate links');
  assert.equal(notice.failure({code: 'content_paid', official_url: 'https://evil.test/video/av1'}).url, '');
  const wait = notice.failure({code: 'content_check_timeout', error: '视频检查超时，请重试', official_url: VIDEO});
  for (const code of ['http_400', 'internet_remote_request_failed']) {
    const relayed = notice.requestNotice({payload: {code, error: 'content_check_timeout'}}, 'retry');
    assert.deepEqual(relayed, wait);
  }
  assert.deepEqual([wait.isError, wait.url], [false, ''], 'an unfinished check is not a restriction');
});

test('the active cache state selects the exact content or lookup message', () => {
  for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language), copy = catalog[language];
    for (const [code, status, key] of [
      ['video_unavailable', 'failed', 'contentGate.unavailable'],
      ['video_check_deferred', 'pending', 'contentGate.deferred'],
      ['content_no_media', 'failed', 'contentGate.noMedia'],
      ['content_paid', 'failed', 'contentGate.paid'],
    ]) {
      assert.equal(notice.selector.cacheMessage(code, status), copy[key]);
      assert.equal(notice.cacheReason(code, 'downloading'), '');
      assert.equal(notice.cacheReason(code, 'ready'), '');
      assert.equal(notice.cacheReason(code + ' ' + SECRET, status), '');
    }
    assert.deepEqual(notice.missing, []);
  }
});

test('a failed request stays on screen long enough to read, other messages keep their time', () => {
  const notice = load('ja'), toast = {classList: {toggle() {}}}, error = Object.assign(new Error('x'), {payload: {error: 'x'}});
  error.contentNotice = notice.requestNotice(error, 'audio');
  assert.equal(notice.paintToast(toast, {}, notice.toastNotice(error, true)), 8000);
  assert.equal(notice.paintToast(toast, {}, notice.toastNotice('保存失败', true)), 0);
});

for (const [operation, code, error, key] of [
  ['draw', 'gatcha_empty_pool', '卡池是空的，请在「自定义卡池」中选择来源', 'gatcha.poolEmpty'],
  ['draw', 'unavailable', '共享曲库暂时不可用', 'gatcha.catalogUnavailable'],
  ['draw', 'empty_pool', '这个范围暂时没有歌曲', 'gatcha.scopeEmpty'],
  ['retry', 'retry_not_allowed', '当前不在自动缓存窗口中', 'cache.retryNotDue'],
  ['audio', 'cache', 'Trusted distribution aria2 packages unavailable', 'error.aria2Missing'],
]) test('request notices preserve the existing translation for ' + key, async () => {
  for (const file of PAGES) for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language, '', {}, file), copy = catalog[language];
    const original = Object.assign(new Error(error), {payload: {code, error}});
    const caught = await notice.explain(operation, Promise.reject(original)).catch(value => value);
    assert.equal(caught, original);
    assert.equal(caught.contentNotice.message, copy[key].replace('{name}', copy['gatcha.poolConfig']), file + ' ' + language);
    assert.equal(caught.contentNotice.url, '');
    assert.deepEqual(notice.missing, []);
  }
});

test('a pending download keeps its original re-download instruction', () => {
  for (const language of ['zh', 'en', 'ja']) {
    const {selector} = load(language);
    for (const text of ['等待当前歌曲重新下载', '缓存文件已清空，等待重新缓存']) {
      assert.equal(selector.cacheMessage(text, 'pending'), catalog[language]['cache.reason.again']);
    }
  }
});

test('only a content refusal can attach an official page to a request error', () => {
  for (const file of PAGES) for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language, '', {}, file);
    for (const code of [...BLOCKED, ...RETRYABLE]) {
      const payload = {error: SECRET, code, official_url: VIDEO};
      assert.equal(notice.requestNotice({payload}, 'add').url, VIDEO);
      assert.equal(notice.requestNotice({payload}, 'draw').url, '');
    }
    for (const code of ['invalid_request', 'new_code', 'queue_full']) {
      const payload = {code, error: SECRET, official_url: VIDEO};
      const result = notice.requestNotice({payload}, 'retry');
      assert.equal(result.message, catalog[language]['error.requestFailed']);
      assert.equal(result.url, '');
    }
  }
});

test('explaining a failure leaves the error itself for the caller to judge', async () => {
  const {explain} = load();
  assert.equal(await explain('add', Promise.resolve(5)), 5);
  const error = Object.assign(new Error('original'), {code: 'duplicate_session_request', status: 409, payload: {code: 'duplicate_session_request', error: 'raw', duplicate_item: {}}});
  const caught = await explain('add', Promise.reject(error)).catch(value => value);
  assert.equal(caught, error);
  assert.deepEqual([caught.message, caught.code, caught.status, caught.payload.error], ['original', 'duplicate_session_request', 409, 'raw']);
  assert.ok(caught.contentNotice.message);
});

test('an interactive notice follows only the song this request added', () => {
  const {addedMessage} = load(), done = '已加入';
  const item = (id, interactive, extra = {}) => ({id, item_incarnation_id: id, requester_name: 'A', bvid: 'BV1' + id.repeat(9), aid: 12, content: {interactive}, ...extra});
  const noted = (songs, url, before = {}) => addedMessage(done, before, {playlist: songs}, 'A', url) !== done;
  const film = item('a', true), plain = item('b', false);
  const SHORT = 'https://b23.tv/x', TUBE = 'https://www.youtube.com/watch?v=dQw4w9WgXcQ';
  for (const [songs, url, expected] of [
    [[film], film.bvid, true], [[film, plain], 'https://www.bilibili.com/video/' + film.bvid, true], [[film, plain], plain.bvid, false],
    [[film], SHORT, true], [[film], 'av12', true], [[film], 'https://www.bilibili.com/video/av12?p=1', true], [[film], '【歌】 ' + SHORT + ' 复制打开', true],
    // Two new songs under one name: this request's own song is unknown.
    [[film, plain], SHORT, false], [[film, plain], 'av12', false], [[film, plain], TUBE, false],
    [[film], TUBE, false], [[film], 'https://youtu.be/dQw4w9WgXcQ', false], [[film], 'av13', false], [[film], '', false], [[film], undefined, false], [[film], 'https://evil.test/x', false],
    [[item('a', true, {requester_name: 'B'})], SHORT, false], [[plain], SHORT, false], [[item('a', true, {bvid: ''})], SHORT, false],
  ]) assert.equal(noted(songs, url), expected, `${songs.map(entry => entry.id)} ${url}`);
  assert.equal(noted([film], film.bvid, {playlist: [film]}), false, 'an older song is not this request');
  assert.equal(noted([film, plain], SHORT, {playlist: [plain]}), true, 'only new songs count');
});

// Runs the statement each page really uses when a snapshot arrives.
function announcer(file) {
  const [statement] = read(file).match(/const cacheFailure = [\s\S]*?\n  if \(cacheFailure\) setAppMessage\(.*\);\r?\n/) || [];
  assert.ok(statement, `${file} announces a new failure`);
  const scope = vm.createContext({URL, Date, navigator: {userAgent: ''}, document: {documentElement: {dataset: {}}}, t: key => catalog.zh[key] || key, state: {language: 'zh'}});
  scope.window = scope;
  vm.runInContext(read('content-notice.js'), scope);
  vm.runInContext(read('part-selector.js'), scope);
  const run = vm.runInContext(`(before, snapshot) => { const said = [], state = {data: before}, setAppMessage = message => said.push(message), localizedCacheMessage = message => message;\n${statement}return said; }`, scope);
  return (before, after) => [...run(before, after)];
}
const PAGES = ['app.js', 'remote.js'];
const broken = (id, cache_message = 'content_vip', cache_status = 'failed') => ({item_incarnation_id: id, cache_status, cache_message});

test('a snapshot announces the first song with a new failure, whatever its identity', () => {
  const {selector} = load(), P1 = 'P1 [durl_missing]', P2 = 'P2 [durl_missing]';
  const named = item => item?.cache_status === 'failed' && !/^缓存不可用:/.test(item.cache_message || '') && Boolean(selector.extractionMessage(item.cache_message));
  // The plain rule: compare with the first earlier entry of the same identity.
  const expected = (before, after) => {
    const found = [after.current_item, ...(after.playlist || [])].find(item => {
      if (!named(item)) return false;
      const previous = [before?.current_item, ...(before?.playlist || [])].find(entry => entry?.item_incarnation_id === item.item_incarnation_id);
      return !previous || previous.cache_status !== 'failed' || previous.cache_message !== item.cache_message;
    });
    return found ? [found.cache_message] : [];
  };
  const cases = [
    ['first snapshot', null, {current_item: null, playlist: [broken('a', P1), broken('b', P2)]}, [P1]],
    ['current song first', {playlist: []}, {current_item: broken('b', P2), playlist: [broken('a', P1)]}, [P2]],
    ['queue order, not the earlier order', {playlist: [broken('a', '', 'pending'), broken('b', '', 'pending')]}, {playlist: [broken('b', P2), broken('a', P1)]}, [P2]],
    ['unchanged ones are passed over', {playlist: [broken('a', P1), broken('b', '', 'pending')]}, {playlist: [broken('a', P1), broken('b', P2)]}, [P2]],
    ['nothing new', {current_item: broken('b', P2), playlist: [broken('a', P1)]}, {current_item: broken('a', P1), playlist: [broken('b', P2)]}, []],
    ['another reason is said again', {playlist: [broken('a', P1)]}, {playlist: [broken('a', P2)]}, [P2]],
    ['a repeated identity follows its first entry', {playlist: [broken('a', P1), broken('a', P2)]}, {playlist: [broken('a', P1), broken('a', P2)]}, [P2]],
    ['the current song comes before the queue', {current_item: broken('a', P2), playlist: [broken('a', P1)]}, {playlist: [broken('a', P1)]}, [P1]],
    ['missing identities match each other', {current_item: broken(undefined, P1), playlist: []}, {playlist: [broken(undefined, P1)]}, []],
    ['an empty current song counts as a missing identity', {current_item: null, playlist: [broken(undefined, P1)]}, {playlist: [broken(undefined, P1)]}, [P1]],
    ['null is not a missing identity', {current_item: broken(undefined, P1), playlist: []}, {playlist: [broken(null, P1)]}, [P1]],
    ['no lists at all', {}, {}, []],
  ];
  // A fixed sequence, so a failure can be repeated.
  let seed = 53;
  const pick = values => values[(seed = (seed * 48271) % 2147483647) % values.length];
  const item = () => pick([null, undefined, 0, 0, 0, 0, 0, 0]) === 0
    ? broken(pick([undefined, null, 'a', 'b', 'c']), pick([P1, P2, 'content_vip', 'socket closed', '缓存不可用: x']), pick(['failed', 'failed', 'failed', 'pending'])) : null;
  const snapshot = () => ({current_item: item(), playlist: pick([undefined, 1, 1, 1, 1]) && Array.from({length: pick([0, 1, 2, 3, 4, 5])}, item)});
  const mixed = Array.from({length: 3000}, () => [pick([null, 1, 1, 1, 1, 1]) && snapshot(), snapshot()]);
  assert.ok(mixed.filter(([before, after]) => expected(before, after).length).length > 500 && mixed.filter(([before, after]) => !expected(before, after).length).length > 500);
  for (const file of PAGES) {
    const announce = announcer(file);
    for (const [name, before, after, said] of cases) {
      assert.deepEqual(expected(before, after), said, name);
      assert.deepEqual(announce(before, after), said, `${file}: ${name}`);
    }
    for (const [before, after] of mixed) assert.deepEqual(announce(before, after), expected(before, after), `${file} ${JSON.stringify([before, after])}`);
  }
});

test('looking for new failures reads the earlier queue at most once', () => {
  const size = 2000, failed = 200;
  const songs = Array.from({length: size}, (_, n) => n < size - failed ? broken(`s${n}`, '', 'pending') : broken(`s${n}`));
  const counted = list => {
    const seen = {reads: 0};
    seen.list = new Proxy(list, {get(target, key) { if (typeof key === 'string' && /^\d+$/.test(key)) seen.reads += 1; return Reflect.get(target, key); }});
    return seen;
  };
  for (const file of PAGES) {
    const announce = announcer(file);
    const same = counted(songs);
    assert.deepEqual(announce({playlist: same.list}, {playlist: songs}), []);
    assert.equal(same.reads, size, `${file}: ${failed} unchanged failures`);
    const last = counted(songs);
    assert.deepEqual(announce({playlist: last.list}, {playlist: [...songs.slice(0, -1), broken(`s${size - 1}`, 'content_paid')]}), ['content_paid']);
    assert.equal(last.reads, size, `${file}: only the last one is new`);
    const calm = counted(songs);
    assert.deepEqual(announce({playlist: calm.list}, {playlist: songs.slice(0, size - failed)}), []);
    assert.equal(calm.reads, 0, `${file}: no failure, nothing to compare`);
  }
});

test('plain states and reasons count only as the exact whole text', () => {
  const states = [['content_paid', 'failed'], ['content_no_media', 'failed'], ['video_unavailable', 'failed'], ['video_check_deferred', 'pending']];
  for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language), copy = catalog[language], generic = {failed: copy['cache.reason.general'], pending: copy['status.pendingCache'], downloading: copy['cache.caching']};
    for (const [code, status] of states) {
      const item = cache_message => ({cache_status: status, cache_message});
      assert.ok(notice.itemNote(item(code)) && notice.itemLabel(item(code)));
      for (const raw of [code + ' ', ' ' + code, code + '\n', code + '\nextra', code + '\r\nextra', '\n' + code, code + '\t', code + '\u3000']) {
        assert.deepEqual([notice.selector.cacheMessage(raw, status), notice.cacheReason(raw, status), notice.itemNote(item(raw)), notice.itemLabel(item(raw)), notice.stateLabel(item(raw)), notice.retryMode(item(raw))],
          [generic[status], '', '', '', '', status === 'failed' ? 'now' : ''], `${language} ${JSON.stringify(raw)}`);
      }
    }
    // Only an extraction marker may carry more text, and only its page is read.
    for (const raw of ['P2 [durl_codec]', 'P2 [durl_codec] ' + SECRET, 'P2 [durl_codec]\n' + SECRET, '缓存失败: P2 [durl_codec]\r\n' + SECRET])
      assert.equal(notice.selector.cacheMessage(raw, 'failed'), copy['cache.durl_codec'].replace('{page}', 2));
  }
});

test('one rule decides whether a song can be retried', () => {
  const {retryMode} = load();
  const item = (cache_status, code = null, extra = {}) => ({cache_status, cache_message: '', content: {interactive: false, code}, ...extra});
  for (const code of BLOCKED) for (const status of ['failed', 'downloading', 'pending', 'ready']) assert.equal(retryMode(item(status, code)), '', `${status} ${code}`);
  assert.equal(retryMode({cache_status: 'failed', cache_message: 'content_paid'}), '');
  for (const code of [...RETRYABLE, null]) {
    assert.equal(retryMode(item('failed', code)), 'now');
    assert.equal(retryMode(item('downloading', code)), 'stalled');
    for (const status of ['pending', 'queued', 'ready']) assert.equal(retryMode(item(status, code)), '');
    assert.equal(retryMode(item('downloading', code, {cache_download_tracks: [{phase: 'validating'}, {phase: 'ready'}]})), '', 'checking a finished file is no stall');
    assert.equal(retryMode(item('downloading', code, {cache_download_tracks: [{phase: 'downloading'}, {phase: 'ready'}]})), 'stalled');
  }
  assert.equal(retryMode(null), '');
});

test('only the older iOS App\'s Remote, which cannot open links, explains without one', () => {
  const webkit = 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko)';
  const ipad = webkit.replace('iPhone; CPU iPhone OS', 'iPad; CPU OS'), desktop = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)';
  // The older shell has a bare WKWebView. The current one marks itself and hands tapped links to the system browser.
  const older = [webkit + ' Mobile/15E148', webkit, ipad + ' Mobile/15E148', desktop];
  const current = [webkit, ipad, desktop].flatMap(agent => [agent + ' bilikaraRemoteMode/1', agent + ' Mobile/15E148 bilikaraRemoteMode/1']);
  for (const [agent, links] of [...older.map(agent => [agent, false]), ...current.map(agent => [agent, true]),
    [webkit + ' Version/17.5 Mobile/15E148 Safari/604.1', true], [webkit + ' CriOS/120.0 Mobile/15E148 Safari/604.1', true], [webkit + ' Mobile/15E148 MicroMessenger/8.0', true],
    ['Mozilla/5.0 (Linux; Android 14; Pixel 8; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/120.0 Mobile Safari/537.36 bilikaraRemoteMode/1', true], ['', true]]) {
    const notice = load('zh', agent);
    assert.equal(notice.canOpenLinks(), links, agent);
    const failed = notice.failure({code: 'content_paid', official_url: VIDEO});
    assert.match(failed.message, /会员/);
    assert.equal(failed.url, links ? VIDEO : '', agent);
  }
  const host = load('zh', webkit + ' Mobile/15E148');
  host.install({open() {}});
  assert.equal(host.canOpenLinks(), true, 'the iOS Host opens links through its own bridge');
});

test('queue notes: clear restrictions explain and stop retrying, uncertain ones stay retryable', () => {
  const notice = load();
  const item = (cache_status, code, extra = {}) => ({cache_status, cache_message: code, content: {interactive: false, code, official_url: VIDEO}, ...extra});
  for (const code of BLOCKED) {
    assert.match(notice.itemNote(item('failed', code)), /^这首歌现在不能播放：.+。可以从队列删除。$/);
    assert.match(notice.itemNote(item('pending', code)), /可以从队列删除/);
    assert.equal(notice.retryAllowed(item('failed', code)), false, code);
    assert.equal(notice.itemNote(item('ready', code)), '', 'a song already playing is not interrupted');
    assert.equal(notice.itemNote(item('downloading', code)), '', 'progress wins over an old reason');
  }
  for (const code of RETRYABLE) {
    assert.ok(notice.itemNote(item('failed', code)));
    assert.equal(notice.retryAllowed(item('failed', code)), true, code);
    for (const status of ['pending', 'queued', 'downloading', 'ready'])
      assert.equal(notice.itemNote(item(status, code)), '', `${status} clears ${code}`);
  }
  assert.equal(notice.itemNote({cache_status: 'failed', cache_message: 'P2 [durl_missing] none', content: {code: null}}), '');
  assert.equal(notice.retryAllowed({cache_status: 'failed', cache_message: 'P2 [durl_missing] none'}), true);
  // Public snapshots carry the code in cache_message alone.
  assert.match(notice.itemNote({cache_status: 'failed', cache_message: 'content_paid'}), /付费或会员内容.*可以从队列删除/);
  assert.equal(notice.retryAllowed({cache_status: 'failed', cache_message: 'content_paid'}), false);
  assert.equal(notice.itemNote({cache_status: 'pending'}), '', 'an unchecked old item is never called paid');
  assert.match(notice.itemNote({cache_status: 'ready', content: {interactive: true, code: null}}), /只会播放第一段/);
});

test('a restricted song reads as unplayable whatever its cache job says, unless it can play', () => {
  const item = (cache_status, code) => ({cache_status, cache_message: '', content: {interactive: false, code}});
  for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language), label = catalog[language]['contentGate.state'];
    for (const code of BLOCKED) {
      for (const status of ['failed', 'pending', 'queued', ''])
        assert.deepEqual([notice.displayStatus(item(status, code)), notice.stateLabel(item(status, code))], ['failed', label], `${status} ${code}`);
      for (const status of ['ready', 'downloading'])
        assert.deepEqual([notice.displayStatus(item(status, code)), notice.stateLabel(item(status, code))], [status, '']);
    }
    for (const code of [...RETRYABLE, null]) for (const status of ['failed', 'pending', 'downloading', 'ready'])
      assert.deepEqual([notice.displayStatus(item(status, code)), notice.stateLabel(item(status, code))], [status, ''], `${status} ${code}`);
    assert.deepEqual([notice.displayStatus(null), notice.stateLabel(undefined)], ['', '']);
    assert.deepEqual(notice.missing, []);
  }
});

test('a missing video and a postponed check are ordinary states, not restrictions', () => {
  const plain = (cache_status, cache_message, content = {interactive: false, code: null, official_url: VIDEO}) => ({cache_status, cache_message, content});
  for (const language of ['zh', 'en', 'ja']) {
    const notice = load(language), gone = catalog[language]['contentGate.unavailable'], later = catalog[language]['contentGate.deferred'];
    assert.ok(gone && later && gone !== later);
    assert.equal(notice.itemNote(plain('failed', 'video_unavailable')), gone);
    assert.equal(notice.itemNote(plain('pending', 'video_check_deferred')), later);
    assert.ok(notice.itemLabel(plain('failed', 'video_unavailable')) && notice.itemLabel(plain('pending', 'video_check_deferred')));
    for (const [code, text, isError] of [['video_unavailable', gone, true], ['video_check_deferred', later, false]]) {
      assert.equal(notice.selector.extractionMessage(code), text, 'toasts, the stage and rows share the wording');
      assert.equal(notice.retryAllowed(plain('failed', code)), true);
      for (const status of ['ready', 'downloading']) assert.equal(notice.itemNote(plain(status, code)), '', 'a playable or resumed song shows neither');
      const failed = notice.failure({code, error: code, official_url: VIDEO});
      assert.deepEqual([failed.message, failed.isError, failed.url], [text, isError, '']);
      assert.equal(notice.requestNotice({payload: {code, error: code}}, 'draw').message, text);
    }
    assert.equal(notice.itemNote(plain('failed', 'content_paid', {interactive: false, code: 'content_paid'})), notice.itemNote(plain('failed', 'video_unavailable', {interactive: false, code: 'content_paid'})), 'a confirmed restriction comes first');
    assert.equal(notice.itemNote(plain('pending', 'video_check_deferred', {interactive: true, code: null})), later);
    assert.deepEqual(notice.missing, []);
  }
});

test('cache text shared by toasts, rows and separate tracks translates codes and keeps durl pages', () => {
  const {selector, missing} = load();
  assert.equal(selector.extractionMessage('P2 [durl_missing] no audio'), catalog.zh['cache.durl_missing'].replace('{page}', '2'));
  assert.equal(selector.extractionMessage('content_no_media'), catalog.zh['contentGate.noMedia']);
  assert.equal(selector.extractionMessage('下载失败 content_no_media'), '');
  assert.deepEqual(missing, []);
});

test('an accepted interactive video adds its notice to its own success only', () => {
  const {addedMessage} = load(), first = catalog.zh['contentGate.interactive'];
  const song = (id, bvid, interactive = true, requester_name = 'Alice') => ({id, item_incarnation_id: `${id}1`, bvid, requester_name, content: {interactive, code: null}});
  const a = song('a', 'BV1aaaaaaaaa'), b = song('b', 'BV1bbbbbbbbb', false), added = (before, after, url, name = 'Alice') =>
    addedMessage('已加入队尾', {playlist: before}, {playlist: after}, name, url);
  assert.equal(added([], [a], 'https://www.bilibili.com/video/BV1aaaaaaaaa?p=1'), `已加入队尾 ${first}`);
  assert.equal(added([], [a], 'https://b23.tv/short'), `已加入队尾 ${first}`, 'a short link names no other video');
  assert.equal(added([], [a, b], 'BV1bbbbbbbbb'), '已加入队尾', 'another request in the same moment keeps its own notice');
  assert.equal(added([a], [a], 'BV1aaaaaaaaa'), '已加入队尾');
  assert.equal(added([], [a], 'BV1aaaaaaaaa', 'Bob'), '已加入队尾');
  assert.equal(addedMessage('已加入队尾', undefined, undefined, 'Bob', ''), '已加入队尾');
});

test('gacha says what it skipped, and explains when every draw was restricted', () => {
  const notice = load();
  assert.equal(notice.drawMessage({}, 'x'), 'x');
  assert.match(notice.drawMessage({skipped_content_code: 'content_vip'}, ''), /付费或会员/);
  assert.match(notice.drawMessage({skipped_content_code: 'content_vip'}, '曲库缩水'), /^曲库缩水 .*付费或会员/);
  for (const payload of [{code: 'content_series', error: 'content_series'}, {error: 'content_series'}]) {
    const seen = notice.requestNotice({payload: {...payload, official_url: VIDEO}}, 'draw');
    assert.match(seen.message, /番剧.*再抽一次/);
    assert.equal(seen.url, '', 'a random draw offers no page to open');
  }
});

test('both pages load the shared notice, and the public Remote ships it', () => {
  const host = read('index.html'), remote = read('remote.html');
  for (const [html, app] of [[host, '/app.js'], [remote, '/remote.js']]) {
    assert.match(html, /href="\/content-notice\.css"/);
    assert.ok(html.indexOf('src="/content-notice.js"') > 0 && html.indexOf('src="/content-notice.js"') < html.indexOf(`src="${app}"`));
  }
  const sync = readFileSync(new URL('../scripts/sync_internet_remote_assets.ps1', import.meta.url), 'utf8');
  const workflow = readFileSync(new URL('../.github/workflows/internet-remote-sync.yml', import.meta.url), 'utf8');
  for (const file of ['content-notice.js', 'content-notice.css']) {
    assert.ok(sync.includes(`"${file}"`), file);
    assert.ok(workflow.includes(`static/${file}`), file);
  }
  assert.ok(workflow.includes('node --check static/content-notice.js'));
  // Upload sharing belongs to the Host page alone.
  assert.match(host, /src="\/catalog-upload\.js"/);
  assert.doesNotMatch(remote + read('controller.html') + sync, /catalog-upload/);
});

// A small stand-in for page nodes: enough to see what is replaced or kept.
function fakeNode(tag = 'div') {
  const node = {tag, dataset: {}, children: [], attributes: {}, listeners: {}, writes: 0, hidden: false,
    classList: {names: new Set(), toggle(name, on) { on ? this.names.add(name) : this.names.delete(name); }, add(name) { this.names.add(name); }, contains(name) { return this.names.has(name); }},
    addEventListener(type, call) { (this.listeners[type] ||= []).push(call); },
    append(...parts) { this.children.push(...parts); }, focus() {}, contains: other => other === node, matches: () => false,
    setAttribute(name, value) { this.attributes[name] = value; }, removeAttribute(name) { delete this.attributes[name]; },
    getClientRects: () => [{}], querySelector: () => null, scrollIntoView() {}};
  Object.defineProperty(node, 'textContent', {get: () => node.text || '', set: text => { node.writes++; node.text = text; node.children = []; }});
  return node;
}

test('repainting an unchanged note keeps its link node, a changed one replaces it', () => {
  const notice = load('zh', '', {createElement: fakeNode}), row = fakeNode();
  const item = {cache_status: 'failed', content: {interactive: false, code: 'content_paid', official_url: VIDEO}};
  const paint = item => notice.paintNote(row, notice.itemNote(item), item);
  paint(item);
  const link = row.children.at(-1);
  assert.equal(link.href, VIDEO);
  for (const extra of [{}, {cache_progress: 40}, {cache_activity_at: 9}]) paint({...item, ...extra});
  assert.deepEqual([row.children.at(-1) === link, row.writes], [true, 1], 'other snapshots leave the note alone');
  paint({...item, content: {...item.content, official_url: VIDEO + '?p=2'}});
  assert.deepEqual([row.children.at(-1) === link, row.children.at(-1).href], [false, VIDEO + '?p=2']);
  paint({cache_status: 'ready', content: item.content});
  assert.deepEqual([row.children.length, row.textContent], [0, '']);
});

// Runs the real notice module against a page whose geometry the test controls.
async function uploadNotice(view) {
  const nodes = {}, posts = [], windowListeners = {}, saved = {enabled: true, informed: false};
  for (const id of ['notice', 'notice-panel', 'notice-text', 'notice-more', 'toggle', 'settings', 'message']) nodes[id] = fakeNode();
  const {notice, 'notice-text': text} = nodes, buttons = ['off', 'keep'].map(name => Object.assign(fakeNode('button'), {dataset: {catalogUploadChoice: name}}));
  notice.contains = node => node === notice || node === text;
  const document = {activeElement: null, body: fakeNode('body'), visibilityState: 'visible', querySelector: () => null, querySelectorAll: () => buttons,
    getElementById: id => id.startsWith('catalog-upload-') ? nodes[id.slice('catalog-upload-'.length)] : null, addEventListener() {},
    createRange: () => ({selectNodeContents() {}, getClientRects: () => view.lines}), elementFromPoint: () => view.covered ? document.body : text};
  const scope = vm.createContext({document, innerWidth: 800, innerHeight: 600, t: key => key, setAppMessage() {}, clientHeaders: () => ({}),
    state: {uploadNoticeOpen: false}, scheduleTopControlPopoverPositionSync() {}, dismissRemoteQrPreview() {}, MutationObserver: class { observe() {} disconnect() {} },
    addEventListener: (type, call) => { windowListeners[type] = call; },
    fetchHostApi: async () => ({ok: true}), parseApiResponse: async () => ({ok: true, data: {...saved}}),
    apiPost: async (_url, change) => { posts.push({...change}); return {...Object.assign(saved, change)}; }});
  scope.window = scope;
  vm.runInContext(read('catalog-upload.js'), scope);
  const settle = () => new Promise(resolve => setTimeout(resolve, 0));
  scope.BilikaraCatalogUpload.sync({available: true});
  await settle();
  assert.equal(notice.hidden, false);
  scope.BilikaraCatalogUpload.setOpen(true);
  return {posts, open: scope.BilikaraCatalogUpload.setOpen, saved, notice, toggle: nodes.toggle,
    press: async name => { for (const call of notice.listeners.click) call({target: {closest: selector => selector.includes('choice') ? buttons.find(button => button.dataset.catalogUploadChoice === name) : null}}); await settle(); },
    flip: async checked => { nodes.toggle.checked = checked; for (const call of nodes.toggle.listeners.change) call(); await settle(); },
    back: async () => { windowListeners.focus(); await settle(); }};
}

test('only an upload notice whose whole text is in view is answered', async () => {
  const line = (top, left = 10) => ({top, bottom: top + 20, left, right: left + 300, width: 300, height: 20}), whole = [line(100), line(120)];
  for (const [name, view] of Object.entries({above: {lines: [line(-100)]}, 'cut at the edge': {lines: [line(-6), line(14)]}, below: {lines: [line(100), line(590)]},
    beside: {lines: [line(100, 700)]}, 'without text': {lines: []}, covered: {lines: whole, covered: true}})) {
    const page = await uploadNotice(view);
    await page.press('keep');
    assert.deepEqual([page.posts, page.notice.hidden], [[], false], `${name}: keeping needs the text`);
    await page.flip(false);
    assert.deepEqual(page.posts, [{enabled: false}], `${name}: the switch saves only itself`);
    const stop = await uploadNotice(view);
    await stop.press('off');
    assert.deepEqual([stop.posts, stop.notice.hidden], [[{enabled: false}], true], `${name}: turning off is honored`);
  }
  for (const [press, saved] of [['keep', {informed: true}], ['off', {enabled: false, informed: true}]]) {
    const page = await uploadNotice({lines: whole});
    await page.press(press);
    assert.deepEqual([page.posts, page.notice.hidden], [[saved], true]);
  }
  // Closed again, its answers answer nothing.
  const closed = await uploadNotice({lines: whole});
  closed.open(false);
  for (const name of ['off', 'keep']) await closed.press(name);
  assert.deepEqual(closed.posts, []);
  // Another window answered: coming back reads that instead of asking again.
  const stale = await uploadNotice({lines: whole});
  Object.assign(stale.saved, {enabled: false, informed: true});
  await stale.back();
  assert.deepEqual([stale.notice.hidden, stale.toggle.checked, stale.posts], [true, false, []]);
});
