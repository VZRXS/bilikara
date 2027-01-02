// The rules of static/local-video-playback.js that need no page: what the copy of a local
// song is called while it is prepared, and why it could not be.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8');
const translations = JSON.parse(read('i18n.json')).languages;
const t = (key, values = {}) => (translations.zh[key] ?? assert.fail(`no text for ${key}`)).replace(/\{(\w+)\}/g, (_, name) => values[name]);
const window = {};
vm.runInNewContext(read('local-video-playback.js'), {window, performance});
const api = window.BilikaraLocalVideoPlayback;

test('the shared cache hint recognizes local failures before downloader recovery advice', () => {
  for (const language of ['zh', 'en', 'ja']) {
    const window = { BilikaraLocalVideoPlayback: api };
    const translate = key => translations[language][key] ?? assert.fail(key);
    vm.runInNewContext(read('part-selector.js'), { window, BilikaraLocalVideoPlayback: api, t: translate });
    const show = code => window.BilikaraPartSelector.cacheMessage(code, 'failed');
    for (const reason of ['offline', 'read_timeout', 'write_failed', 'missing_component', 'damaged', 'source_changed']) {
      assert.equal(show(reason), translate('localVideo.reason.' + reason));
    }
    assert.equal(show('no_space'), translate('cache.reason.storage'));
    assert.equal(show('backend_failure'), translate('localVideo.reason.general'));
    assert.equal(show('缓存失败: YouTube media transfer failed (forbidden, HTTP 403)'), translate('cache.reason.youtube'));
  }
});

test('only an exact capability tells that this client may know of local videos', () => {
  for (const value of [undefined, null, false, 2, true, '1']) assert.equal(api.available({capabilities: {local_videos: value}}), false);
  assert.equal(api.available(null), false);
  assert.equal(api.available({}), false);
  assert.equal(api.available({capabilities: {local_videos: 1}}), true);
});

test('a song is local by either way in which a Host says it', () => {
  for (const item of [{media_source: {provider: 'local'}}, {local_video: {device_name: null}}]) assert.equal(api.isLocal(item), true);
  for (const item of [null, {}, {media_source: {provider: 'bilibili'}}, {local_video: null}]) assert.equal(api.isLocal(item), false);
});

test('every reason has a text in three languages, and an unknown one shows nothing of the system', () => {
  const codes = read('local-video-playback.js').match(/new Set\(\[([\s\S]*?)\]\)/)[1].match(/[a-z_]+/g);
  assert.ok(codes.includes('permission_lost') && codes.includes('source_changed'));
  for (const language of ['zh', 'en', 'ja']) for (const code of codes) assert.ok(translations[language][`localVideo.reason.${code}`], `${language} ${code}`);
  const general = t('localVideo.reason.general');
  for (const code of ['', undefined, 'C:\\Videos\\private.mkv', 'toString', 'backend_failure']) assert.equal(api.reasonText(code, t), general);
  assert.equal(api.cacheText({cache_status: 'failed', cache_message: 'C:\\Videos\\private.mkv'}, t), t('localVideo.cache.failed'));
  assert.equal(api.cacheText({cache_status: 'failed', cache_message: 'no_audio'}, t), t('localVideo.reason.no_audio'));
  assert.equal(api.cacheText({cache_status: 'downloading'}, t), t('localVideo.cache.preparing'));
  assert.deepEqual(['overlap', 'read_failed', 'write_failed', 'WRITE_FILE_FAILED', null].map(code => api.saveRefusal(code, t)),
    [t('localVideo.saveInSource'), t('localVideo.saveUnchecked'), t('localVideo.saveFailed'), '', '']);
});

test('a preparation shows how far it is, and the songs behind it say what they wait for', () => {
  const song = (id, cache_status, cache_progress = 0, provider = 'local') => ({id, cache_status, cache_progress, media_source: {provider}});
  const text = (item, current_item, language = 'zh') => {
    const say = (key, values = {}) => Object.entries(values).reduce((s, [k, v]) => s.replace(`{${k}}`, v), translations[language][key]);
    return api.cacheText(item, say, {current_item, playlist: [item]});
  };
  const long = song('a', 'downloading', 41.9);
  assert.deepEqual(['zh', 'en', 'ja'].map(l => text(long, null, l)), ['正在准备 41%', 'Loading 41%', '準備中 41%']);
  assert.equal(text(song('a', 'downloading'), null, 'en'), translations.en['localVideo.cache.rowPreparing']);
  assert.equal(text(song('a', 'downloading', 99.99)), '正在准备 99%');
  assert.equal(text(song('a', 'downloading')), t('localVideo.cache.preparing'));
  for (const status of ['pending', 'queued']) assert.equal(text(song('b', status), long), '等前一首准备好');
  // Nothing local is being prepared: it does not wait for another one.
  for (const other of [undefined, song('a', 'ready'), song('a', 'downloading', 5, 'bilibili'), song('b', 'downloading')]) {
    assert.equal(text(song('b', 'queued'), other), t('localVideo.cache.queued'));
  }
  assert.equal(api.behind(song('b', 'queued', 0, 'bilibili'), {current_item: long, playlist: []}), false);
});

test('the texts of local videos are complete, and none is left over', () => {
  const keys = Object.keys(translations.zh).filter(key => key.startsWith('localVideo.'));
  for (const language of ['en', 'ja']) assert.deepEqual(Object.keys(translations[language]).filter(key => key.startsWith('localVideo.')).sort(), [...keys].sort(), language);
  const used = ['app.js', 'remote.js', 'local-video-playback.js', 'local-videos.js', 'local-video-files.js', 'export-download.js', 'song-detail.js', 'index.html', 'remote.html'].map(read).join('');
  for (const [, key] of used.matchAll(/["'](localVideo\.[a-zA-Z_.]+)["']/g)) assert.ok(translations.zh[key] || key.endsWith('.'), key);
  // local-videos.js accepts an explicit short key or derives help from the control's key.
  assert.deepEqual(keys.filter(key => {
    const short = key.slice('localVideo.'.length);
    return !key.includes('.reason.') && ![key, short, short.replace(/Help$/, '')]
      .some(name => used.includes(`"${name}"`));
  }), []);
});
