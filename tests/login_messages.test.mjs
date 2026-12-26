import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const read = file => readFileSync(new URL('../static/' + file, import.meta.url), 'utf8').replaceAll('\r\n', '\n');
const catalog = JSON.parse(read('i18n.json')).languages;

function load(language) {
  const missing = [];
  const scope = vm.createContext({t(key, values = {}) {
    let text = catalog[language][key];
    if (text === undefined) { missing.push(key); return key; }
    for (const [name, value] of Object.entries(values)) text = text.split(`{${name}}`).join(String(value));
    return text;
  }});
  scope.window = scope;
  vm.runInContext(read('login-messages.js'), scope);
  return {...scope.BilikaraLoginMessages, missing};
}

// Every Chinese sentence of the login code is either worded in three languages
// or listed here with the reason why no page shows it.
const LOGIN_SOURCES = ['rust-runtime/src/login_service.rs', 'rust-runtime/src/native_host/login.rs', 'rust-runtime/src/desktop_login.rs',
  'rust-runtime/src/status_service.rs', 'rust-runtime/src/app_state/native_session.rs', 'rust-runtime/src/native_host/mod.rs', 'src-tauri/src/bilibili_login.rs'];
// These files word much else; here only the login and the start-up warning count.
const MIXED = /status_service|native_session|native_host\/mod/, ITS_OWN = /登录|曲库来源配置/;
const STARTUP_COOKIE = '环境变量 Cookie 未通过登录验证，已保留原登录状态；可在软件中重新登录';
const LOGIN_NOT_SHOWN = {
  // Answers of /api/config/cookie, which no page calls.
  '请同时提供有效的 SESSDATA 和 bili_jct': 'cookie route', 'Cookie 格式无效': 'cookie route', 'Cookie 无效或已过期，请重新登录': 'cookie route',
  '请先登录 Bilibili 或提供 SESSDATA 和 bili_jct': 'cookie route', '配置已实时生效': 'cookie route',
  '无法验证 Bilibili 登录': 'cookie route; the other callers replace it',
  'Bilibili 登录 · bilikara': 'title of the native window, which no page words',
  'DownKyi/aria2c 下载需要登录 Bilibili，请登录后重新下载': 'cache message with a rule of its own',
};
// Sentences of earlier versions; the current sources do not hold them.
const LOGIN_EARLIER = ['请使用哔哩哔哩 App 扫码登录', '已登录', 'BBDown 登录失败，请重试'];

test('every login sentence of the Host is worded in the language of the page', () => {
  const source = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8').replaceAll('\r\n', '\n').split('#[cfg(test)]\nmod tests {')[0]
    .replace(/^\s*\/\/.*$/gm, '');
  const said = new Set(LOGIN_SOURCES.flatMap(file => {
    const found = [...source(file).matchAll(/"((?:[^"\\]|\\.)*[\u4e00-\u9fff](?:[^"\\]|\\.)*)"/g)].map(match => match[1]);
    assert.ok(found.length, file + ' still says something');
    return MIXED.test(file) ? found.filter(text => ITS_OWN.test(text)) : found;
  }));
  for (const text of Object.keys(LOGIN_NOT_SHOWN)) assert.ok(said.has(text), `the sources no longer say: ${text}`);
  for (const page of ['app.js', 'remote.js']) assert.ok(!read(page).includes('/api/config/cookie'));
  // The Host appends this one to another warning, so it starts with a space.
  const appended = [...said].filter(text => text.includes('曲库来源配置'));
  assert.deepEqual(appended, [' 曲库来源配置损坏，已备份原文件并恢复默认来源']);
  assert.ok(said.has(STARTUP_COOKIE) && said.has('Bilibili 已登录（设备私有存储）'));
  for (const language of ['zh', 'en', 'ja']) {
    const {startupMessage, loginTitle} = load(language), words = catalog[language];
    const cookie = words['login.environment'], sources = words['startup.sourcesRestored'];
    assert.equal(startupMessage(STARTUP_COOKIE), cookie);
    assert.equal(startupMessage(appended[0]), sources);
    assert.equal(startupMessage(STARTUP_COOKIE + appended[0]), `${cookie} ${sources}`);
    if (language === 'en') assert.doesNotMatch(cookie + sources, /[\u3000-\u9fff]/);
    if (language === 'ja') assert.match(sources, /[\u3040-\u309f]/);
    for (const text of ['新的启动警告', '登录已过期，请重新扫码', '新的启动警告' + appended[0], STARTUP_COOKIE + '。' + appended[0], STARTUP_COOKIE + appended[0] + ' 还有别的']) assert.equal(startupMessage(text), text);
    assert.equal(startupMessage(''), '');
    // Statistics that kept their old format, alone or after the others.
    const upgrades = [...readFileSync(new URL('../rust-runtime/src/app_state/native_persistence.rs', import.meta.url), 'utf8').matchAll(/"(K 歌统计这次没有升级成功[^"]+)"/g)].map(match => match[1]);
    assert.equal(upgrades.length, 4);
    const worded = upgrades.map(text => startupMessage(' ' + text));
    assert.equal(new Set(worded).size, 4);
    upgrades.forEach((text, i) => {
      assert.doesNotMatch(worded[i], /[{}]|startup\./);
      if (language === 'en') assert.doesNotMatch(worded[i], /[\u3000-\u9fff]/);
      if (language === 'ja') assert.match(worded[i], /[\u3040-\u309f]/);
      assert.equal(startupMessage(`${STARTUP_COOKIE}${appended[0]} ${text}`), `${cookie} ${sources} ${worded[i]}`);
      assert.equal(startupMessage(`${appended[0]} ${text}`), `${sources} ${worded[i]}`);
      for (const other of [text + ' 还有别的', text.replace('下次', '以后'), text.replace(/成功(（.*?）)?/, '成功（别的原因）')]) assert.equal(startupMessage(other), other);
    });
    assert.equal(loginTitle('Bilibili 已登录（设备私有存储）'), 'Bilibili ' + words['login.savedOnDevice']);
    for (const text of ['Bilibili 已登录', 'BBDown 已登录', '未登录', '登录已过期，请重新扫码', 'Bilibili 已登录（新的说明）', 'B 站登录请求失败，请检查网络后重试'])
      assert.equal(loginTitle(text).match(/Bilibili|哔哩哔哩|B ?站/g).length, 1, `${language}: ${loginTitle(text)}`);
  }
  const shown = [...said].filter(text => !Object.hasOwn(LOGIN_NOT_SHOWN, text) && !appended.includes(text));
  assert.ok(shown.length > 30, 'the sentences were found');
  const table = [...read('login-messages.js').split('const loginSentences = new Map([')[1].split(']);')[0].matchAll(/^    \["([^"]+)", "([^"]+)"\],$/gm)];
  for (const [, text] of table) assert.ok(said.has(text) || LOGIN_EARLIER.includes(text), `no source says: ${text}`);
  assert.equal(new Set(table.map(row => row[1])).size, table.length);
  for (const language of ['zh', 'en', 'ja']) {
    const {loginMessage, missing} = load(language), words = new Map(table.map(([, text, key]) => [text, catalog[language][key]]));
    for (const text of [...shown, ...LOGIN_EARLIER]) {
      const real = text.replace('{}', '412'), result = loginMessage(real);
      assert.ok(words.has(text) || text === 'B 站登录返回 HTTP {}', `no words for: ${text}`);
      assert.equal(result, words.get(text) ?? catalog[language]['login.http'].replace('{status}', '412'));
      if (language === 'en') assert.doesNotMatch(result, /[\u3000-\u9fff]/, text);
      if (language === 'ja') assert.match(result, /[\u3040-\u30ff]|ログイン/, text);
      if (words.get(text) === undefined) assert.ok(result.includes('412'));
    }
    assert.deepEqual(missing, []);
  }
});

test('an unlisted login sentence stays as the Host wrote it', () => {
  for (const language of ['zh', 'en', 'ja']) {
    const {loginMessage} = load(language);
    // Parts of listed sentences used to decide; these would have been misread.
    for (const text of ['请改用短信或扫码登录', '设备登录失败：新的原因', '正在启动 BBDown 登录（第二次）', 'B 站登录返回 HTTP 12', 'B 站登录返回 HTTP 412，请稍后', 'toString', 'backend unavailable'])
      assert.equal(loginMessage(text), text);
    assert.equal(loginMessage(` ${LOGIN_EARLIER[0]} `), catalog[language]['service.scanWithBilibiliApp']);
    for (const empty of ['', null, undefined]) assert.equal(loginMessage(empty), '');
  }
});
