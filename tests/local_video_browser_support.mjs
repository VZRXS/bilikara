// A real Host page with local songs put into its state. All names are made up.
import assert from 'node:assert/strict';
import path from 'node:path';
import {mkdirSync, mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {root} from './desktop_construction_support.mjs';
import {RunningHost, isolatedEnvironment, removeAfterHosts} from './native_host_support.mjs';

const fileId = index => index.toString(16).padStart(32, '0');
const SONGS = [['夜空のシグナル', '青葉メロディ'], ['Paper Lantern', 'The Quiet Rooms'], ['风起之前', '林间电台'], ['星屑ドライブ', 'ミナト'], ['Neon Harbor', 'Vela'],
  ['雨后的操场', '白昼乐队'], ['ひかりの庭', '小鳥遊レイ'], ['Last Train Home Tonight, or the Long Way Around the Bay', 'June Park'], ['山海之间', '沈默'], ['カラフル・ノート', 'ことり'],
  ['Slow Orbit', 'Satellite Kids'], ['长夜慢跑', '旧唱片']];
function songs(count) {
  return Array.from({length: count}, (_, index) => {
    const [title, artist] = SONGS[index % SONGS.length], round = Math.floor(index / SONGS.length);
    return {file_id: fileId(index + 1), title: round ? `${title} ${round + 1}` : title, artist, subtitle: artist,
      duration_ms: 151000 + (index * 37 % 120) * 1000, cover_id: index % 6 === 5 ? null : fileId(index + 1), state: 'available', reason: null};
  });
}
export async function startHost(t, binary) {
  const directory = mkdtempSync(path.join(process.env.BILIKARA_TEST_TMP || tmpdir(), 'bilikara-local-video-'));
  mkdirSync(directory, {recursive: true});
  removeAfterHosts(t, directory);
  return RunningHost.start(binary, directory, [directory, path.join(root, 'static')], isolatedEnvironment(directory), true);
}

// The state itself stays the Host's; only what a later backend adds is put in.
function patchState({capability, patch, platform}) {
  window.localVideoFixture = {capability, patch};
  if (platform) window.confirm = () => true;
  const parse = JSON.parse, json = Response.prototype.json;
  const add = value => {
    const data = value?.data ?? value;
    if (data?.capabilities && Array.isArray(data.playlist)) {
      data.capabilities.local_videos = window.localVideoFixture.capability ? 1 : undefined;
      Object.assign(data, window.localVideoFixture.patch);
    }
    return value;
  };
  JSON.parse = (...args) => add(parse(...args));
  Response.prototype.json = function () { return json.call(this).then(add); };
}

let guests = 0;
export async function openPage(t, browser, host, {remote = false, platform = '', capability = true, theme = 'light', language = 'zh', patch = {}, ...options} = {}) {
  const context = await browser.newContext({viewport: {width: 1280, height: 860}, ...options});
  t.after(() => context.close());
  await context.addInitScript(patchState, {capability, patch, platform});
  await context.addInitScript(({theme, language}) => {
    localStorage.setItem('bilikara.ui.theme', theme); localStorage.setItem('bilikara.ui.language', language);
  }, {theme, language});
  // The phone layout reads its language from the Host, which all pages here share.
  await context.route('**/api/ui-language', route => route.fulfill({json: {ok: true, data: {language}}}));
  // Nothing outside the Host is asked.
  await context.route(url => new URL(url).origin !== host.base, route => route.abort());
  if (platform) await context.route(host.base + '/', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(String(error)));
  if (remote) {
    await page.goto(host.base + '/remote');
    await page.locator('#remote-identity-input').fill(`点歌人${++guests}`);
    await page.locator('#remote-identity-submit').click();
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden', timeout: 10000});
  } else {
    await page.goto(host.bootstrapUrl);
    if (platform) await page.goto(host.base + '/');
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  }
  return {page, context, errors};
}

export async function settled(page) {
  await page.evaluate(async () => {
    await document.fonts.ready;
    const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const moving = () => document.getAnimations().filter(animation => animation.playState === 'running' && animation.effect?.getTiming().iterations !== Infinity);
    await frame();
    while (moving().length) { await Promise.all(moving().map(animation => animation.finished.catch(() => {}))); await frame(); }
  });
}
// What a later state changes, as the page would receive it.
export const push = (page, change) => page.evaluate(change => {
  Object.assign(window.localVideoFixture.patch, change.patch || {});
  if ('capability' in change) window.localVideoFixture.capability = change.capability;
  state.data = {...state.data, ...(change.patch || {}), capabilities: {...state.data.capabilities, local_videos: window.localVideoFixture.capability ? 1 : undefined}};
  render();
}, change);
export function queueItem(index, status, reason = '', extra = {}) {
  const song = songs(12)[index];
  return {id: `local-${index}`, item_incarnation_id: `local-${index}-a`, media_source: {provider: 'local', device_id: 'host', file_id: song.file_id},
    title: song.title, display_title: song.title, artist: song.artist, owner_name: '', bvid: '', duration_ms: song.duration_ms, original_url: '', resolved_url: '', cover_url: '',
    requester_name: ['小林', '阿葵', 'Mika'][index % 3], cache_status: status, cache_message: reason, audio_variants: [], ...extra};
}

export const phone = {viewport: {width: 390, height: 844}, hasTouch: true, isMobile: true};
export const until = (page, check, value) => page.waitForFunction(check, value, {timeout: 9000});
export const change = push;
export async function assertEventually(check) {
  const end = performance.now() + 9000;
  while (!check()) { assert.ok(performance.now() < end, String(check)); await new Promise(resolve => setTimeout(resolve, 40)); }
}
