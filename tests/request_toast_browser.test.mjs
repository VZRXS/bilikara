// After a request both clients name the song, its singer and its place in the list.
import assert from 'node:assert/strict';
import {mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts} from './native_host_support.mjs';

const skip = process.platform !== 'linux';
let alpha;
before(async () => { if (!skip) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 300000});

for (const client of ['desktop', 'phone', 'remote']) test(`${client}: a request names its song, its singer and its place`, {skip, timeout: 60000}, async t => {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-request-toast-'));
  removeAfterHosts(t, home);
  const host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  t.after(() => host.close());
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const context = await browser.newContext({viewport: client === 'desktop' ? {width: 1440, height: 900} : {width: 390, height: 844}, reducedMotion: 'reduce'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (url.pathname !== '/' || client !== 'phone') return route.continue();
    const response = await route.fetch();
    return route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, 'data-host-platform="android"')});
  });
  const page = await context.newPage(), remote = client === 'remote', singer = remote ? 'Phone' : '小林';
  page.setDefaultTimeout(8000);
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  if (remote) {
    await page.locator('#remote-identity-input').fill('Phone'); await page.locator('#remote-identity-submit').click();
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  const request = (title, place, language = 'zh') => page.evaluate(async ({title, place, singer, remote, language}) => {
    await setLanguage(language);
    // The Host's answer, without the way to Bilibili: another singer's song comes in the same moment.
    const song = (id, name) => ({id, display_title: title, requester_name: name, cache_status: 'pending', cache_message: '', item_incarnation_id: id});
    const filled = Array.from({length: Math.max(0, place - 1)}, (_, index) => song(`old-${index}`, singer));
    const known = {...state.data, current_item: place ? song('playing', 'Alice') : null, playlist: filled};
    const answer = place ? {...known, playlist: [...filled, song('new', singer), song('other', 'Alice')]} : {...known, current_item: song('new', singer), playlist: [song('other', 'Alice')]};
    state.data = known;
    if (remote) { apiPost = async () => answer; applyStateSnapshot = () => {}; } else apiPostStateSnapshot = async () => { state.data = answer; return true; };
    selectedRequesterName = () => singer; if (!remote) { validatedRequesterNameForAdd = () => singer; render = () => {}; }
    await (remote ? addByUrl('https://www.bilibili.com/video/BV1xx411c7mD') : handleAddByUrl('https://www.bilibili.com/video/BV1xx411c7mD', 'tail', {}, 'search'));
    const toast = document.getElementById('app-toast'), box = node => { const {left, right, top, height} = node.getBoundingClientRect(); return {left, right, top, height}; };
    const heading = toast.querySelector('.request-toast-title'), tag = toast.querySelector('.requester-meta');
    return {title: heading.textContent, place: toast.querySelector('.request-toast-place').lastChild.textContent.trim(), singer: tag.textContent.trim(), toast: box(toast), heading: box(heading), tag: box(tag), width: innerWidth};
  }, {title, place, singer, remote, language});
  for (const [place, language, expected] of [[4, 'zh', '列表第 4 首'], [1, 'zh', '下一首播放'], [0, 'zh', '马上播放'], [12, 'en', 'No. 12 in the list'], [3, 'ja', 'リストの 3 曲目']]) {
    const shown = await request('残酷な天使のテーゼ (TV size) '.repeat(place === 12 ? 6 : 1).trim(), place, language);
    assert.deepEqual([shown.place, shown.heading.height, shown.tag.height], [expected, 20, 18], JSON.stringify(shown));
    assert.ok(shown.singer.includes(singer) && shown.toast.left >= 16 && shown.toast.right <= shown.width - 16 && shown.toast.height <= 68, JSON.stringify(shown));
  }
  const plain = await page.evaluate(() => { setAppMessage(t('list.resorted')); const toast = document.getElementById('app-toast'); return [toast.classList.contains('is-request'), toast.querySelector('.requester-meta') === null, toast.textContent.trim().startsWith(t('list.resorted'))]; });
  assert.deepEqual(plain, [false, true, true], 'the next message has nothing of it');
});
