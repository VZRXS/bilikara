import { readSourceText as readFileSync } from './frontend_contract_support.mjs';
// Existing frontend checks transferred to node:test; no Python execution.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { globSync, readdirSync } from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { root, runNative } from './desktop_construction_support.mjs';
const ROOT = root;
import { contains, hasContent, iterableValues, concatenate, markupSummary, subtract } from './frontend_contract_support.mjs';
async function checked(program, args, cwd) { const result = await runNative(program, args, process.env, 120000, cwd); assert.equal(result.status, 0, result.stdout + result.stderr); return result; }
const STATIC = path.join(ROOT, "static");
test('every dialog and tab row in the markup has a name in all languages', () => {
  const catalogs = Object.values(JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')).languages);
  for (const file of ['index.html', 'remote.html', 'controller.html']) {
    const html = readFileSync(path.join(STATIC, file), 'utf8');
    const attribute = (tag, name) => tag.match(new RegExp(`\\s${name}="([^"]*)"`))?.[1];
    for (const [tag] of html.matchAll(/<dialog\b[^>]*>|<\w+\b[^>]*\srole="(?:dialog|tablist)"[^>]*>|<select id="requester-select"[^>]*>/g)) {
      // The confirmation takes the title or the sentence of each question.
      if (attribute(tag, 'id') === 'confirm-popover') continue;
      const title = attribute(tag, 'aria-labelledby');
      const key = title ? html.match(new RegExp(`\\sid="${title}"[^>]*?(?:>\\s*<span)?\\sdata-i18n="([^"]+)"`))?.[1] : attribute(tag, 'data-i18n-aria-label');
      assert.ok(key && catalogs.every(words => words[key]), `${file}: ${tag} is named by ${key}`);
    }
  }
});

test('both clients format full and incremental UID pulls as complete localized sentences', () => {
  const {languages} = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8'));
  for (const file of ['app.js','remote.js']) {
    const source = readFileSync(path.join(STATIC, file), 'utf8');
    const start = source.indexOf('function gatchaUidResultMessage(');
    const format = source.slice(start, source.indexOf('\n}', start) + 2);
    for (const [language, words] of Object.entries(languages)) {
      const scope = vm.createContext({t:(key, params={}) => words[key].replace(/\{(\w+)\}/g, (_,name) => String(params[name]))});
      vm.runInContext(format, scope);
      for (const mode of ['full','incremental']) for (const added of [true,false]) {
        const result = scope.gatchaUidResultMessage({name:'Sora', added, cache:{mode,added_count:2,total_count:7}});
        assert.match(result,/Sora/);
        assert.match(result,/2.*7/);
        assert.doesNotMatch(result,/[{}]/);
        if (language === 'ja') assert.ok(result.includes(mode === 'full' ? 'すべての動画' : '最新の動画'));
        if (language === 'en') {
          assert.ok(result.includes(mode === 'full' ? 'all videos' : 'the latest videos'));
          assert.doesNotMatch(result,/\b(All|Latest|Added)\b/);
        }
        if (language === 'zh') assert.ok(result.includes(mode === 'full' ? '所有稿件' : '最新稿件'));
      }
    }
  }
});

test('both clients agree counted English nouns with their number', () => {
  const catalog = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8'));
  for (const [file, translations] of [['app.js', catalog.languages], ['remote.js', catalog]]) {
    const source = readFileSync(path.join(STATIC, file), 'utf8');
    const start = source.indexOf('\nfunction t(key');
    const scope = vm.createContext({state:{language:'en', translations}});
    vm.runInContext(source.slice(start, source.indexOf('\n}', start) + 2), scope);
    for (const [key, one, many] of [
      ['history.requestCount', 'Requested 1 time', 'Requested 2 times'], ['list.count', '(1 song)', '(2 songs)'],
      ['favlist.mediaCount', '1 video', '2 videos'], ['display.displayCount', '1 display detected', '2 displays detected'],
    ]) assert.deepEqual([scope.t(key, {count:1}), scope.t(key, {count:'2'})], [one, many], `${file} ${key}`);
    // The Host sends these two to the TV renderer, which has the count.
    if (file === 'app.js') for (const key of ['player.totalSongs']) assert.equal(scope.t(key), catalog.languages.en[key]);
    for (const [language, words] of Object.entries(catalog.languages)) {
      scope.state.language = language;
      for (const [key, text] of Object.entries(words)) {
        const names = [...text.matchAll(/\{(\w+)(?:\|[^{}]*)?\}/g)].map(match => match[1]);
        // The statistics keep a second entry, `…One`, for a single one (`unit` in play-stats.js).
        for (const value of `${key}One` in words ? [5] : [1, 5]) assert.doesNotMatch(scope.t(key, Object.fromEntries(names.map(name => [name, /count|total|limit|seconds/i.test(name) ? value : 'x']))),
          /\{\w+|\b1 (songs|times|items|videos|folders|tags|results|requests|plays|tracks|seconds)\b/, `${file} ${language} ${key}`);
      }
    }
  }
});

test('a counted English label is never looked up without its count', () => {
  const english = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')).languages.en;
  const bare = readdirSync(STATIC).filter(name => name.endsWith('.js')).flatMap(name =>
    [...readFileSync(path.join(STATIC, name), 'utf8').matchAll(/\b(?:t|tr|translate)\(\s*["']([\w.-]+)["']\s*\)/g)]
      .filter(([, key]) => /\{\w+\|/.test(english[key] || '')).map(([, key]) => `${name} ${key}`));
  // The composited cast card counts by itself (cast_session/overlay/stage.rs `counted`).
  assert.deepEqual(bare, ['app.js player.totalSongs']);
});

test('update results from Rust are worded for the reader in every language', () => {
  const catalog = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')), source = readFileSync(path.join(STATIC, 'app.js'), 'utf8');
  const rust = ['native_host/updates.rs', 'native_host/updates/desktop_install.rs'].map(file => readFileSync(path.join(ROOT, 'rust-runtime/src', file), 'utf8')).join('\n');
  const slice = name => { const start = source.indexOf(`\nfunction ${name}(`); return source.slice(start, source.indexOf('\n}', start) + 2); };
  const scope = vm.createContext({state:{translations:catalog.languages}});
  vm.runInContext(['t', 'updateRefusal', 'localizedUpdateMessage'].map(slice).join('\n'), scope);
  // [what Rust reports, the page's own sentence]
  const told = [
    ['无法读取 Android 发布信息，请检查网络后重试', 'updateNetworkFailed'],
    ['无法读取发布信息，请检查网络后重试', 'updateNetworkFailed'],
    ['正在下载并校验 APK；完成后由系统确认安装', 'updateApkDownloading'],
    ['系统安装器已打开；取消后可重新点击更新', 'updateInstallerOpened'],
    ['请允许安装此来源的应用，再返回点击更新', 'updateAllowSource'],
    ['APK 下载、校验或安装未完成，可重试；已安装的测试版不能直接升级为正式版', 'updateApkFailed'],
    ['发现 Android 更新；当前是测试签名包，请使用本地测试 APK 更新。正式签名包启用应用内安装。', 'updateTestBuild'],
    ['发现桌面更新。下载后将校验原生包结构与完整性；旧 Python 包无法安装。确认更新后应用将重新启动。', 'desktopUpdateFound'],
    ['正在下载更新；验证原生包后将关闭并重新启动应用', 'updateStarting'],
    ['正在验证并准备原生桌面包', 'updateVerifying'],
    ['原生更新包已验证，等待桌面重启', 'updateRestarting'],
    ['正在等待独立更新程序就绪', 'updateRestarting'],
    ['没有找到可用的 Release。', 'noUpdateAvailable'],
    ['没有找到可用的正式版。', 'noUpdateAvailable'],
  ];
  const listed = [...slice('localizedUpdateMessage').matchAll(/"([^"]*[\u4e00-\u9fff][^"]*)"(?:: |\) return t\()"service\./g)].map(match => match[1]);
  assert.deepEqual(listed.sort(), told.map(([message]) => message).sort());
  for (const [message, key] of told) {
    assert.ok(rust.includes(`"${message}"`), `${message} is still what Rust reports`);
    for (const language of ['zh', 'en', 'ja']) {
      scope.state.language = language;
      const text = scope.localizedUpdateMessage({state:'failed', error:message});
      assert.equal(text, catalog.languages[language]['service.' + key], `${language} ${message}`);
      assert.doesNotMatch(text, /Python|原生包/, 'not the package format');
    }
    assert.doesNotMatch(catalog.languages.en['service.' + key], /[\u4e00-\u9fff]/, message);
  }
  scope.state.language = 'en';
  for (const update of [{state:'failed', operation:'check', error:'未知原因'}, {state:'failed', operation:7, message:'未知原因'},
    {state:'up_to_date', message:'当前已是最新版本（v1）。'}, {state:'idle', message:'可检查 Android 更新'}])
    assert.doesNotMatch(scope.localizedUpdateMessage(update), /[\u4e00-\u9fff]/, JSON.stringify(update));
  assert.equal(scope.localizedUpdateMessage({state:'available', message:'发现 Android 更新；当前是测试签名包，请使用本地测试 APK 更新。正式签名包启用应用内安装。'}), catalog.languages.en['service.updateTestBuild'], 'a test build says how it updates');
  scope.state.language = 'zh';
  assert.equal(scope.localizedUpdateMessage({state:'failed', error:'无法读取 Android 发布信息，请检查网络后重试'}), catalog.languages.zh['service.updateNetworkFailed'], 'no platform the reader may not use');
  assert.doesNotMatch(source, /setAppMessage\(update\.message/, 'the raw sentence is never shown');
  scope.state.language = 'zh';
  for (const error of ['overlap', 'possible_original']) assert.equal(scope.localizedUpdateMessage({state:'failed', error}), catalog.languages.zh['localVideo.updateBlocked'], 'no bare code is shown');
  assert.equal(scope.localizedUpdateMessage({state:'failed', error:'具体原因'}), '具体原因', 'Chinese keeps the specific reason');
});

test('refusals from the Host are worded in the reader\'s language on both clients', () => {
  const dictionary = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')), catalog = dictionary.languages;
  const bare = text => text.replace(/\\\n\s*/g, '').replace(/[ \t]+/g, '');
  const rust = globSync('rust-runtime/src/**/*.rs', {cwd: ROOT}).map(file => readFileSync(path.join(ROOT, file), 'utf8')).join('\n');
  const rustBare = bare(rust).replace(/\{\w*\}/g, '{}');
  const slice = (source, name) => {
    const start = source.indexOf(`\nfunction ${name}(`);
    return source.slice(start, source.indexOf('\n}', start) + 2);
  };
  const shared = readFileSync(path.join(STATIC, 'part-selector.js'), 'utf8');
  const english = [...shared.matchAll(/^    "([a-z][^"]+)": "([\w.]+)",$/gmi)];
  const keys = Object.keys(catalog.zh).filter(key => key.startsWith('hostError.'));
  assert.ok(keys.length >= 70 && english.length >= 8);
  for (const key of keys) assert.ok(rustBare.includes(`"${bare(catalog.zh[key]).replace(/\{\w+\}/g, '{}')}`), `${key} is still what Rust reports`);
  for (const [, message, key] of english) assert.ok(rust.includes(`"${message}`) && catalog.en[key], `${message} is still what Rust reports`);
  for (const [file, translations] of [['app.js', catalog], ['remote.js', dictionary]]) {
    const source = readFileSync(path.join(STATIC, file), 'utf8'), scope = vm.createContext({window:{}, state:{translations}});
    vm.runInContext([...['t', 'localizedApiMessage', 'localizedBBDownLoginMessage', 'localizedGatchaTaskMessage', 'localizedCacheMessage'].map(name => slice(source, name)), shared,
      'globalThis.BilikaraPartSelector = window.BilikaraPartSelector'].join('\n'), scope);
    const show = (language, message) => { scope.state.language = language; return scope.localizedApiMessage(message); };
    for (const key of keys) {
      const raw = catalog.zh[key].replace(/\{\w+\}/g, '412'), fill = text => text.replace(/\{\w+\}/g, '412');
      for (const language of ['zh', 'en', 'ja']) assert.equal(bare(show(language, raw)), bare(fill(catalog[language][key])), `${file} ${language} ${raw}`);
      assert.doesNotMatch(show('en', raw), /[\u4e00-\u9fff]/, key);
    }
    for (const [, message, key] of english) assert.equal(show('zh', message), catalog.zh[key], message);
    // Listed in the client because its own wording differs from the Host's.
    for (const [message, key] of [
      ['请先登录 Bilibili 或提供 SESSDATA 和 bili_jct', 'gatcha.loginOnHost'],
      ['请输入 B 站视频链接', 'error.linkNeeded'],
      ['当前仅支持普通 B 站视频 URL 或 BV/av 号', 'error.linkUnsupported'],
      ['Invalid YouTube video ID', 'request.youtubeInvalid'],
      ['当前不在自动缓存窗口中', 'cache.retryNotDue'],
      ['请先在服务端添加本场 KTV 用户', 'session.requireUsers'],
      ['请登录 Bilibili 账号或输入 Cookie', 'gatcha.loginOnHost'],
      ['曲库更新失败，请稍后重试', 'gatcha.refreshFailed'],
    ]) {
      assert.ok(rust.includes(`"${message}`) && shared.includes(`"${message}": `), `${message} is still what Rust reports`);
      for (const language of ['zh', 'en', 'ja']) assert.equal(show(language, message), catalog[language][key], `${file} ${language} ${message}`);
    }
    // Rust ends this one with "check the network" for every kind of failure.
    assert.ok(rust.includes('无法获取视频信息（{}），请检查网络'));
    for (const [kind, key] of [['network', 'videoInfoNetwork'], ['invalid_request', 'videoInfoLink'], ['invalid_response', 'videoInfoFailed'], ['state', 'videoInfoFailed']])
      for (const language of ['zh', 'en', 'ja']) assert.equal(show(language, `无法获取视频信息（${kind}），请检查网络`), catalog[language]['error.' + key], `${file} ${language} ${kind}`);
    assert.equal(show('en', '选择的视频分P无效'), catalog.en['hostError.videoPartWrong']);
    assert.equal(show('en', '没有登记过的原因'), '没有登记过的原因', 'an unlisted reason stays readable');
    // A code alone does not say who refused, and YouTube never asks for a Bilibili login.
    assert.equal(show('zh', 'D1 returned HTTP 403'), 'D1 returned HTTP 403');
    assert.equal(show('zh', '缓存失败: media access was forbidden (HTTP 403)'), catalog.zh['cache.refused']);
    assert.equal(show('zh', '缓存失败: YouTube media transfer failed (forbidden, HTTP 403)'), catalog.zh['cache.reason.youtube']);
    // Neither client has a cookie field, and the Remote cannot sign in at all.
    const cookie = '请登录 Bilibili 账号或输入 Cookie';
    assert.ok(rust.includes(`"${cookie}"`), `${cookie} is still what Rust reports`);
    for (const language of ['zh', 'en', 'ja']) assert.equal(show(language, cookie), catalog[language]['gatcha.loginOnHost'], `${file} ${language}`);
  }
});

test('why a source update failed is worded in the reader\'s language', () => {
  const dictionary = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')), catalog = dictionary.languages;
  const read = file => readFileSync(path.join(STATIC, file), 'utf8');
  const slice = (source, name) => {
    const start = source.indexOf(`\nfunction ${name}(`);
    return source.slice(start, source.indexOf('\n}', start) + 2);
  };
  for (const [file, translations] of [['app.js', catalog], ['remote.js', dictionary]]) {
    const source = read(file), said = [];
    const scope = vm.createContext({window: {}, state: {translations}, elements: {}, setGatchaUidMessage: message => said.push(message)});
    vm.runInContext([...['t', 'localizedApiMessage', 'localizedBBDownLoginMessage', 'localizedGatchaTaskMessage', 'localizedCacheMessage', 'nativeFailureText', 'syncGatchaTaskTerminalMessage']
      .map(name => slice(source, name)), read('part-selector.js'), read('source-status.js'), read('export-download.js'),
      'globalThis.BilikaraPartSelector = window.BilikaraPartSelector; window.BilikaraExportDownload = BilikaraExportDownload'].join('\n'), scope);
    const finish = (language, last_error) => {
      Object.assign(scope.state, {language, data: {gatcha: {last_status: 'idle'}}});
      scope.syncGatchaTaskTerminalMessage();
      scope.state.data = {gatcha: {last_status: 'failed', last_message: '抽卡缓存更新失败。', last_error, last_updated_at: said.length + 1}};
      scope.syncGatchaTaskTerminalMessage();
      return said.at(-1);
    };
    for (const language of ['zh', 'en', 'ja']) {
      const copy = catalog[language], failed = copy['gatcha.refreshFailed'];
      assert.equal(finish(language, '账号已切换，曲库任务已取消'), `${failed} ${copy['hostError.sourcesAccountChanged']}`, `${file} ${language}`);
      assert.equal(finish(language, '曲库更新失败，请稍后重试'), failed, `${file} ${language} says it once`);
      assert.equal(finish(language, '没有登记过的原因'), language === 'zh' ? `${failed} 没有登记过的原因` : failed, `${file} ${language}`);
    }
  }
});

test('limits of an Internet room are worded in the reader\'s language', () => {
  const dictionary = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')), catalog = dictionary.languages;
  const read = file => readFileSync(path.join(STATIC, file), 'utf8');
  const slice = (source, name) => {
    const start = source.indexOf(`\nfunction ${name}(`);
    return source.slice(start, source.indexOf('\n}', start) + 2);
  };
  const scope = vm.createContext({window:{}, state:{translations:dictionary}});
  vm.runInContext([...['t', 'localizedApiMessage', 'localizedBBDownLoginMessage', 'localizedGatchaTaskMessage', 'localizedCacheMessage'].map(name => slice(read('remote.js'), name)), read('part-selector.js'),
    'globalThis.BilikaraPartSelector = window.BilikaraPartSelector'].join('\n'), scope);
  const limits = read('internet-remote-host.js').match(/function admitRequest\([^]*?\n  }\n/)[0], client = read('remote-transport-client.js');
  const reported = [...limits.matchAll(/new Error\("([^"]+)"\)/g), client.match(/if \(!match\) throw new Error\("([^"]+)"\)/),
    client.match(/code: "session_user_edit_unavailable", error: "([^"]+)"/)].map(match => match[1]);
  assert.equal(reported.length, 6);
  for (const message of reported) for (const language of ['zh', 'en', 'ja']) {
    scope.state.language = language;
    const shown = scope.localizedApiMessage(message);
    if (language === 'zh') assert.equal(shown, message);
    else assert.ok(shown !== message && Object.values(catalog[language]).includes(shown), `${language} ${message}`);
  }
  for (const language of ['zh', 'en', 'ja']) assert.doesNotMatch(catalog[language]['internetRemote.urlPlaceholder'], /av/, 'a room takes BV and YouTube only');
});

test('failures the native shells report are worded in the reader\'s language', () => {
  const dictionary = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')), catalog = dictionary.languages;
  const read = pattern => globSync(pattern, {cwd: ROOT}).map(file => readFileSync(path.join(ROOT, file), 'utf8')).join('\n');
  const shells = read('src-tauri/src/**/*.rs') + read('src-tauri/gen/android/app/src/main/java/**/*.kt') + read('static/android-export.js');
  const keys = Object.keys(catalog.zh).filter(key => key.startsWith('nativeError.') && key !== 'nativeError.exportWebview');
  assert.ok(keys.length >= 9);
  for (const key of keys) assert.ok(shells.includes(`"${catalog.zh[key]}`), `${key} is still what a shell reports`);
  const slice = (source, name) => {
    const start = source.indexOf(`\nfunction ${name}(`);
    return source.slice(start, source.indexOf('\n}', start) + 2);
  };
  for (const [file, translations] of [['app.js', catalog], ['remote.js', dictionary]]) {
    const source = readFileSync(path.join(STATIC, file), 'utf8'), scope = vm.createContext({window:{}, state:{translations}});
    vm.runInContext([...['t', 'localizedApiMessage', 'localizedBBDownLoginMessage', 'localizedGatchaTaskMessage', 'localizedCacheMessage', 'nativeFailureText'].map(name => slice(source, name)),
      readFileSync(path.join(STATIC, 'part-selector.js'), 'utf8'), readFileSync(path.join(STATIC, 'export-download.js'), 'utf8'),
      'globalThis.BilikaraPartSelector = window.BilikaraPartSelector; window.BilikaraExportDownload = BilikaraExportDownload'].join('\n'), scope);
    const show = (language, error) => { scope.state.language = language; return scope.nativeFailureText(error, catalog[language]['history.exportFailed']); };
    for (const language of ['zh', 'en', 'ja']) {
      // Android and iOS reject with an Error, a Tauri command with the bare sentence.
      for (const error of [new Error('无法打开系统文件保存窗口'), '无法打开系统文件保存窗口']) assert.equal(show(language, error), catalog[language]['nativeError.exportPicker'], file);
      assert.equal(show(language, '无法保存导出文件，请检查剩余空间或重新选择位置'), catalog[language]['remoteExport.saveFailed']);
      assert.equal(show(language, '写入导出文件失败：Access is denied. (os error 5)'), catalog[language]['nativeError.exportWrite'].replace('{error}', 'Access is denied. (os error 5)'));
      assert.equal(show(language, null), catalog[language]['history.exportFailed']);
      // The desktop puts the step in front of the sentence.
      assert.equal(show(language, '[write_file] 写入导出文件失败：permission denied'), catalog[language]['nativeError.exportWrite'].replace('{error}', 'permission denied'));
      assert.equal(show(language, '[write_file] 修正扩展名后的目标文件已存在，请重新选择保存位置'), catalog[language]['nativeError.exportExists']);
      assert.equal(show(language, '文件选择器未返回可写文档'), catalog[language]['remoteExport.locationRefused']);
    }
    for (const step of ['request_backend', 'validate_response']) {
      assert.ok(shells.includes(`staged_error("${step}"`), step);
      assert.equal(show('en', `[${step}] 后端响应缺少 Content-Type`), catalog.en['history.exportFailed']);
      assert.equal(show('zh', `[${step}] 后端响应缺少 Content-Type`), '后端响应缺少 Content-Type', 'no step name for the reader');
    }
    assert.equal(show('en', '后端响应缺少 Content-Type'), catalog.en['history.exportFailed'], 'an internal reason stays in the diagnostics');
    assert.equal(show('zh', '后端响应缺少 Content-Type'), '后端响应缺少 Content-Type');
  }
});

test('dual-screen failures give a reason a person can act on', () => {
  const source = readFileSync(path.join(STATIC, 'app.js'), 'utf8').replace(/\r\n/g, '\n'), start = source.indexOf('\nfunction presentationFailureReason(');
  const shell = globSync('src-tauri/src/**/*.rs', {cwd: ROOT}).map(file => readFileSync(path.join(ROOT, file), 'utf8')).join('\n');
  const scope = vm.createContext({t: key => key});
  vm.runInContext(source.slice(start, source.indexOf('\n}', start) + 2), scope);
  for (const [message, key] of [['the display topology changed; refresh the display list', 'display.reason.changed'], ['the selected presentation display is unavailable', 'display.reason.changed'],
    ['presentation transition is stale or busy', 'display.reason.busy'], ['a presentation transition is already active', 'display.reason.busy'],
    ['physical presentation must finish recovery first', 'display.reason.busy']]) {
    assert.ok(shell.includes(`"${message}"`), message);
    // A Tauri command rejects with the bare sentence.
    for (const error of [message, new Error(message)]) assert.equal(scope.presentationFailureReason(error), key, message);
  }
  assert.equal(scope.presentationFailureReason('macOS display discovery failed with code 7'), 'macOS display discovery failed with code 7');
  assert.equal((source.match(/message: presentationFailureReason\(error\)/g) || []).length, 4);
});

test('the playback engine row names what failed instead of its internal code', () => {
  const source = readFileSync(path.join(STATIC, 'app.js'), 'utf8').replace(/\r\n/g, '\n');
  const {languages} = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8'));
  const scope = vm.createContext({t: key => key});
  for (const name of ['mediaEngineFailureKind', 'mediaEngineReason']) {
    const start = source.indexOf(`\nfunction ${name}(`);
    vm.runInContext(source.slice(start, source.indexOf('\n}', start) + 2), scope);
  }
  for (const [kind, codes] of Object.entries({
    missing: ['', 'native-companion-unavailable', 'native-worker-unavailable', 'native-host-unavailable', 'native-unavailable', 'not-qualified-on-platform'],
    disabled: ['native-disabled'],
    audio: ['native-audio-open', 'native-audio-unavailable', 'native-audio-route-changed'],
    video: ['native-video-decode', 'native-stage-unavailable', 'native-surface-lost', 'native-render-failed'],
    stalled: ['stalled', 'native-playback-stalled', 'native-command-timeout'],
    unknown: ['pipeline-error', 'native-error'],
  })) {
    for (const code of codes) assert.equal(scope.mediaEngineReason(code), `playbackEngine.reason.${kind}`, code);
    for (const words of Object.values(languages)) assert.ok(words[`playbackEngine.reason.${kind}`]);
  }
});

test('a link the desktop cannot open says so', async () => {
  const source = readFileSync(path.join(STATIC, 'app.js'), 'utf8').replace(/\r\n/g, '\n'), shown = [];
  const start = source.indexOf('\nfunction openExternalUrl('), scope = vm.createContext({
    document: {documentElement: {dataset: {hostPlatform: 'desktop'}}}, t: key => key, setAppMessage: (...args) => shown.push(args),
    BilikaraDesktopPlatform: {openExternal: () => Promise.reject('system browser could not open the URL')},
  });
  vm.runInContext(source.slice(start, source.indexOf('\n}', start) + 2), scope);
  scope.openExternalUrl('https://example.com/');
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(shown, [['qr.openFailed', true]]);
  assert.match(source, /applyPrepared\?\.\(update\)\.catch\(\(error\) => setAppMessage\(updateRefusal\(error\) \|\| t\("service\.updateIncomplete"\), true\)\)/, 'nor does an update that cannot start');
});

test('the Remote points to the Host for signing in', () => {
  const page = readFileSync(path.join(STATIC, 'remote.html'), 'utf8');
  assert.match(page, /id="gatcha-login-notice"[^>]*data-i18n="gatcha\.loginOnHost"/);
  const {zh, en, ja} = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')).languages;
  // The sign-in sits in the runtime menu or on My, never in the settings page.
  for (const text of [zh, en, ja].map(words => words['gatcha.loginOnHost'])) assert.doesNotMatch(text, /设置|settings|設定/i);
});

test('cache progress and download failures are worded in the reader\'s language on both clients', () => {
  const dictionary = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8')), catalog = dictionary.languages;
  const rust = ['cache_application.rs', 'cache_runtime.rs', 'http_downloader.rs', 'bilibili_service.rs', 'native_host/cache.rs', 'refused_content.rs']
    .map(file => readFileSync(path.join(ROOT, 'rust-runtime/src', file), 'utf8')).join('\n');
  // [what Rust reports, text that must still be in its sources, translation]
  const reasons = [
    ['缓存失败: 音轨P1: Bilibili login/Cookie is invalid or expired (HTTP 401)', 'is invalid or expired (HTTP 401)', 'login'],
    ['缓存失败: 音轨P1: Bilibili media access is unavailable or requires payment (HTTP 402)', '(HTTP 402)', 'paid'],
    ['缓存失败: 视频轨P1: Bilibili media access was forbidden (HTTP 403)', '(HTTP 403)', 'cache.refused'],
    ['缓存失败: bilikara 不支持番剧、影视等正版内容', '"bilikara 不支持番剧、影视等正版内容"', 'hostError.licensedVideo'],
    ['缓存失败: bilikara 不支持 Bilibili 课程', '"bilikara 不支持 Bilibili 课程"', 'hostError.course'],
    ['缓存失败: bilikara 不支持充电专属和付费视频', '"bilikara 不支持充电专属和付费视频"', 'hostError.paidVideo'],
    ['缓存失败: 请求被风控拦截: risk', '请求被风控拦截: {}', 'limited'],
    ['缓存失败: 视频播放地址不可用: 啥都木有', '视频播放地址不可用: {}', 'unavailable'],
    ['缓存失败: 音轨P1: HTTP range request returned status 503', 'HTTP range request returned status {}', 'http'],
    ['缓存失败: 音轨P1: YouTube media transfer failed (network, HTTP n/a); check network access or retry', 'YouTube media transfer failed (', 'youtube'],
    ['缓存失败: 音轨P1 failed after 10 attempts: 音轨P1: HTTP request failed', 'HTTP request failed', 'network'],
    ['缓存失败: 音轨P1: HTTP range idle timeout after segment retries', 'HTTP range idle timeout', 'network'],
    ['缓存失败: 音轨P1: HTTP response length did not match Content-Length', 'length did not match Content-Length', 'incomplete'],
    ['缓存失败: 音轨P1: failed to write temporary download', 'failed to write temporary download', 'storage'],
    ['缓存失败: Rust Native found no compatible AVC video stream', 'found no compatible AVC video stream', 'noStream'],
    ['缓存不可用: DownKyi 下载工具或设置不可用，请在 Host 检查下载源', '{} 下载工具或设置不可用，请在 Host 检查下载源', 'source'],
    ['缓存不可用: Host 播放器不支持所需的视频解码，请检查媒体能力', 'Host 播放器不支持所需的视频解码，请检查媒体能力', 'decoder'],
    ['缓存失败: 媒体下载失败，请查看诊断或重试', '媒体下载失败，请查看诊断或重试', 'general'],
    ['缓存任务已取消', '"缓存任务已取消"', 'cancelled'],
    ['已禁用自动缓存', '"已禁用自动缓存"', 'disabled'],
    ['仅自动缓存前 3 首，已释放本地缓存', '首，已释放本地缓存"', 'limit'],
    ['缓存文件已清空，等待重新缓存', '"缓存文件已清空，等待重新缓存"', 'again'],
  ];
  const slice = (source, name) => {
    const start = source.indexOf(`\nfunction ${name}(`);
    return source.slice(start, source.indexOf('\n}', start) + 2);
  };
  for (const [file, translations] of [['app.js', catalog], ['remote.js', dictionary]]) {
    const source = readFileSync(path.join(STATIC, file), 'utf8'), scope = vm.createContext({window:{}, state:{translations}});
    vm.runInContext([slice(source, 't'), slice(source, 'localizedCacheMessage'), readFileSync(path.join(STATIC, 'part-selector.js'), 'utf8'),
      'globalThis.BilikaraPartSelector = window.BilikaraPartSelector'].join('\n'), scope);
    const show = (language, message, status = 'failed') => { scope.state.language = language; return scope.localizedCacheMessage(message, status); };
    for (const [message, origin, key] of reasons) {
      assert.ok(rust.includes(origin), `${origin} is still what Rust reports`);
      for (const language of ['zh', 'en', 'ja']) {
        const text = show(language, message);
        assert.equal(text.split(/3|503|DownKyi/)[0], catalog[language][key.includes('.') ? key : 'cache.reason.' + key].split(/\{\w+\}/)[0], `${file} ${language} ${message}`);
        assert.doesNotMatch(text, /[{}]/);
        assert.doesNotMatch(text, language === 'en' ? /[\u4e00-\u9fff]/ : /HTTP|failed/, message);
      }
    }
    // The Host reports its own code; the reader knows the names in the settings.
    for (const [code, name] of [['native', 'Rust Native'], ['downkyi', 'DownKyi'], ['bbdown', 'BBDown']]) for (const language of ['zh', 'en', 'ja'])
      assert.equal(show(language, `缓存不可用: ${code} 下载工具或设置不可用，请在 Host 检查下载源`), catalog[language]['cache.reason.source'].replace('{source}', name), code);
    const progress = 'DownKyi/aria2c · 总计：20 B / 估算中\n视频轨P1（重试中，轨道尝试 2/10）：1 B / 2 B';
    assert.equal(show('en', progress, 'downloading'), 'DownKyi/aria2c · Total: 20 B / estimating');
    assert.equal(show('en', progress.split('\n')[1], 'downloading'), 'Video track P1 (retry 2/10): 1 B / 2 B');
    assert.equal(show('zh', progress, 'downloading'), progress.split('\n')[0]);
    assert.equal(show('en', '音轨P2（校验中）', 'downloading'), 'Audio track P2 (Validating)');
    assert.equal(show('en', '等待 Rust 缓存队列', 'pending'), catalog.en['status.pendingCache']);
    for (const language of ['zh', 'en', 'ja']) {
      for (const unlisted of ['缓存失败: 未知原因', '缓存失败: moov atom missing', 'moov atom missing']) {
        assert.equal(show(language, unlisted), catalog[language]['cache.reason.general'], 'an unlisted reason stays in the diagnostics');
      }
      for (const bare of ['缓存失败', '缓存失败:']) assert.equal(show(language, bare), catalog[language]['cache.failed']);
    }
  }
});

test('Chinese and Japanese copy spaces Latin words and leaves its own characters unspaced', () => {
  const {languages} = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8'));
  const script = '[\\u3040-\\u30fa\\u30fc-\\u30ff\\u4e00-\\u9fff]';
  const stray = new RegExp(`${script} +${script}`), tight = new RegExp(`${script}[A-Za-z]|[A-Za-z]${script}`);
  // Catalog category names keep the spelling their community uses (V家, 东方project).
  const uneven = (language, broken) => Object.entries(languages[language])
    .filter(([key, value]) => typeof value === 'string' && !key.startsWith('search.category.') && broken(value.replace(/<[^>]*>|\{[^}]*\}/g, '0')))
    .map(([key, value]) => `${language} ${key} ${value}`);
  for (const language of ['zh', 'ja']) {
    assert.deepEqual(uneven(language, value => stray.test(value)), []);
    assert.deepEqual(uneven(language, value => tight.test(value)), []);
  }
});

test('no visible text names one brand of receiver', () => {
  const {languages} = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8'));
  const brand = /[纯純]\s*K|Pure\s*K/i;
  for (const [language, words] of Object.entries(languages))
    assert.deepEqual(Object.keys(words).filter(key => brand.test(words[key])), [], language);
  for (const page of ['index.html', 'remote.html', 'controller.html']) assert.doesNotMatch(readFileSync(path.join(STATIC, page), 'utf8'), /[纯純]\s*K|Pure K/, page);
});

test('a delayed bundled startup catalog localizes the latest failure and preserves safe detail', async () => {
  const script = readFileSync(path.join(STATIC, 'startup-i18n.js'), 'utf8');
  const catalog = JSON.parse(readFileSync(path.join(STATIC, 'i18n.json'), 'utf8'));
  for (const [platform, language] of [['android','ja'],['ios','en']]) {
    const config = JSON.parse(readFileSync(path.join(ROOT,'src-tauri',`tauri.${platform}.conf.json`),'utf8'));
    assert.match(config.app.security.csp, /connect-src [^;]*'self'/);
    let resolveFetch;
    const window = {}, status = {dataset:{i18n:`startup.${platform}.checking`}};
    const document = {documentElement:{},getElementById:() => status,querySelectorAll:() => [status]};
    vm.runInNewContext(script,{window,document,localStorage:{getItem:() => null},navigator:{languages:[language]},
      fetch:url => {assert.equal(url,'/i18n.json');return new Promise(resolve => {resolveFetch=resolve;});}});
    const key = platform === 'ios' ? 'startup.ios.cache_storage' : 'startup.android.timeout';
    window.BilikaraStartupCopy.show(key, catalog.languages.zh[key], true, ' (code=test)');
    resolveFetch({ok:true,json:async () => catalog});
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(document.documentElement.lang,language);
    assert.equal(status.textContent,catalog.languages[language]['startup.failed'].replace('{message}',catalog.languages[language][key]+' (code=test)'));
  }
});

const CopyI18nTest = {
async setUpClass() {
this.languages = JSON.parse(readFileSync(path.join(STATIC, "i18n.json"), "utf8"))["languages"];
},
async test_current_static_and_literal_runtime_bindings_resolve() {
let entryPath, key, keys, language, messages, parser, source;
keys = new Set();
for (const entryPath of iterableValues(globSync(path.join(STATIC, "*")))) {
if ((!contains(path.extname(entryPath), [".html", ".js"]))) {
continue;
}
source = readFileSync(entryPath, "utf8");
parser = markupSummary();
Object.assign(parser, markupSummary(source));
Array.from(Array.from(iterableValues(parser.keys)) .filter((key) => (key && (!contains("${", key))))).map((key) => key).forEach(value => keys.add(value));
Array.from(source.matchAll(new RegExp("\\b(?:t|htmlT)\\([\"\\']([\\w.]+)[\"\\']","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1)).forEach(value => keys.add(value));
}
for (const [language, messages] of iterableValues(Object.entries(this.languages))) {
{
assert.deepEqual(subtract(keys, Object.keys(messages)), new Set());
assert.ok(hasContent(Array.from(Array.from(iterableValues(keys))).map((key) => messages[key]).every(Boolean)));
}
}
},
async test_locales_preserve_placeholder_names_and_semantic_slots() {
let action, baseline, english, key, label, language, messages, value;
baseline = this.languages["zh"];
for (const [language, messages] of iterableValues(Object.entries(this.languages))) {
assert.deepEqual(new Set(Object.keys(messages)), new Set(Object.keys(baseline)), language);
for (const [key, value] of iterableValues(Object.entries(messages))) {
assert.deepEqual(new Set((Symbol.iterator in Object(Array.from(value.matchAll(new RegExp("\\{(\\w+)\\}","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1))) ? Array.from(value.matchAll(new RegExp("\\{(\\w+)\\}","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1)) : Object.keys(Array.from(value.matchAll(new RegExp("\\{(\\w+)\\}","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1))))), new Set((Symbol.iterator in Object(Array.from(baseline[key].matchAll(new RegExp("\\{(\\w+)\\}","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1))) ? Array.from(baseline[key].matchAll(new RegExp("\\{(\\w+)\\}","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1)) : Object.keys(Array.from(baseline[key].matchAll(new RegExp("\\{(\\w+)\\}","g")), m => m.length === 1 ? m[0] : m.length === 2 ? m[1] : m.slice(1))))), (String(language) + ":" + String(key)));
}
}
english = this.languages["en"];
for (const [action, label] of iterableValues([["remote.rate", "search.detailRating"], ["gatcha.draw", "gatcha.title"], ["follow.countSongs", "favlist.mediaCount"], ["player.controls", "controller.controls"]])) {
assert.notDeepEqual(english[action], english[label]);
}
assert.deepEqual(english["service.hires"], "Prefer Hi-Res");
},
async test_requester_labels_use_localized_usernames() {
let key, label, language, languages, value;
languages = JSON.parse(readFileSync(path.join(path.join(ROOT, "static"), "i18n.json"), "utf8"))["languages"];
for (const [language, label] of iterableValues([["zh", "用户名"], ["en", "Username"], ["ja", "ユーザー名"]])) {
{
assert.deepEqual(languages[language]["remoteIdentity.inputLabel"], label);
assert.ok(hasContent(languages[language]["internetRemote.passwordPlaceholder"]));
for (const [key, value] of iterableValues(Object.entries(languages[language]))) {
if (key.startsWith("remoteIdentity.")) {
assert.ok(!contains("ID", value));
}
}
}
}
},
async test_join_status_translates_before_and_after_language_changes() {
let result, script;
script = `
const assert = require("assert/strict");
const fs = require("fs");
const vm = require("vm");
const languages = JSON.parse(fs.readFileSync("static/i18n.json", "utf8")).languages;
const source = fs.readFileSync("static/remote-transport-client.js", "utf8").replace(
  "})(globalThis);",
  "globalThis.copy = {state, setConnectionStatus, localize, handleDataMessage, connectionMessageKeys}; })(globalThis);",
);
const notices = [];
const sandbox = {
  CustomEvent: class { constructor(type, init) { this.type = type; this.detail = init.detail; } },
  dispatchEvent: event => { if (event.type === "remote-connection-message") notices.push(event.detail); },
  fetch: () => {}, location: {hash: "#room=synthetic", origin: "https://example.test"},
  localStorage: {getItem: () => "", setItem: () => {}, removeItem: () => {}}, URLSearchParams,
  TextEncoder, crypto: require("node:crypto").webcrypto, btoa, Event,
  setTimeout: () => 0, clearTimeout: () => {}, clearInterval: () => {},
  addEventListener: () => {}, document: {addEventListener: () => {}, documentElement: {dataset: {}}},
};
vm.runInNewContext(fs.readFileSync("static/internet-remote-transport.js", "utf8"), sandbox);
vm.runInNewContext(source, sandbox);
const {state, localize, setConnectionStatus, handleDataMessage, connectionMessageKeys} = sandbox.copy;
for (const messages of Object.values(languages)) {
  for (const key of Object.values(connectionMessageKeys)) assert(messages[key], key);
}
function element() {
  const attributes = new Map();
  return {textContent: "", dataset: {}, disabled: false,
    classList: {toggle: () => {}},
    setAttribute: (key, value) => attributes.set(key, value),
    removeAttribute: key => attributes.delete(key),
    hasAttribute: key => attributes.has(key)};
}
state.connectButton = element();
setConnectionStatus("等待 Host…");
assert.equal(notices.at(-1).message, "等待 Host…"); // Meaningful before catalog initialization.
for (const language of ["en", "ja", "zh"]) {
  const messages = languages[language];
  localize(key => messages[key] || key, () => {});
  assert.equal(notices.at(-1).message, messages["internetRemote.waitingForHost"]);
  for (const legacy of ["等待 Host...", "等待 Host···"]) {
    setConnectionStatus(legacy);
    assert.equal(notices.at(-1).message, messages["internetRemote.waitingForHost"]);
  }
  state.connectButton.disabled = true;
  state.connectButton.setAttribute("aria-busy", "true");
  setConnectionStatus("正在连接…");
  assert.equal(state.connectButton.textContent, messages["remote.connectionConnecting"]);
  assert.equal(state.connectButton.disabled, true);
  setConnectionStatus("正在重新连接…");
  assert.equal(notices.at(-1).message, messages["remote.connectionReconnecting"]);
  assert.notEqual(notices.at(-1).message, messages["remote.connectionConnected"]);
  handleDataMessage({type: "auth.failed", reason: "too_many_attempts"});
  assert.equal(notices.at(-1).message, messages["internetRemote.tooManyAttempts"]);
  assert.equal(state.connectButton.disabled, false);
  assert.equal(state.connectButton.hasAttribute("aria-busy"), false);
  assert.equal(state.connectButton.textContent, messages["internetRemote.connect"]);
  handleDataMessage({type: "auth.failed", reason: "wrong_password"});
  assert.equal(notices.at(-1).message, messages["internetRemote.wrongPassword"]);
  setConnectionStatus("等待 Host…");
}
setConnectionStatus("房间密码错误。", true);
localize(key => languages.en[key] || key, () => {});
assert.equal(notices.at(-1).message, languages.en["internetRemote.wrongPassword"]);
const unknown = '<img src=x onerror="alert(1)"> third-party detail 42';
setConnectionStatus(unknown, true);
localize(key => languages.ja[key] || key, () => {});
assert.equal(notices.at(-1).message, unknown); // Neither translated nor HTML-interpolated.
for (const raw of ["constructor", "toString", "__proto__"]) {
  setConnectionStatus(raw, true);
  assert.equal(notices.at(-1).message, raw);
}
`;
result = (await runNative("node", ["-e", script], process.env, 120000, ROOT));
assert.deepEqual(result.status, 0, concatenate(result.stdout, result.stderr));
}
};
test("CopyI18nTest.test_current_static_and_literal_runtime_bindings_resolve", async () => { const instance = Object.create(CopyI18nTest); await instance.setUpClass(); await instance.test_current_static_and_literal_runtime_bindings_resolve(); });
test("CopyI18nTest.test_locales_preserve_placeholder_names_and_semantic_slots", async () => { const instance = Object.create(CopyI18nTest); await instance.setUpClass(); await instance.test_locales_preserve_placeholder_names_and_semantic_slots(); });
test("CopyI18nTest.test_requester_labels_use_localized_usernames", async () => { const instance = Object.create(CopyI18nTest); await instance.setUpClass(); await instance.test_requester_labels_use_localized_usernames(); });
test("CopyI18nTest.test_join_status_translates_before_and_after_language_changes", async () => { const instance = Object.create(CopyI18nTest); await instance.setUpClass(); await instance.test_join_status_translates_before_and_after_language_changes(); });
