// One shipped page, Host or Remote, on its own real native Host.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {root} from '../desktop_construction_support.mjs';
import {buildNativeAlpha} from '../native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from '../native_host_support.mjs';
import {r7Item} from '../queue_r7_support.mjs';

const explicitAlpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
export const skip = process.platform !== 'linux' && !explicitAlpha && 'Requires the real native Host fixture';
let alpha;
export const prepareHost = async () => { if (!skip) alpha = explicitAlpha || await buildNativeAlpha(); };
// Motion ended and fonts loaded: what is measured next stays.
export const settled = page => page.evaluate(async () => {
  await document.fonts.ready;
  await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getComputedTiming().iterations !== Infinity).map(a => a.finished));
});
// What fits on a line depends on the computer's own font. These pages measure it in the font bilikara ships, as
// cast_stage_browser does. Its bold letters are a little wider than Arial's and Segoe UI's.
export async function useShippedFont(page) {
  await page.route('**/fonts/SourceHanSans-VF.ttf', route => route.fulfill({path: path.join(root, 'static/fonts/SourceHanSans-VF.ttf'), contentType: 'font/ttf'}));
  await page.addStyleTag({content: '@font-face{font-family:Shipped;src:url(/fonts/SourceHanSans-VF.ttf);font-weight:250 900}:root{--font-sans:Shipped!important}'});
  assert.ok(await page.evaluate(async () => (await Promise.all(['400', '700'].map(weight => document.fonts.load(`${weight} 16px Shipped`, 'A曲')))).every(faces => faces.length)), 'the shipped font');
}
// A native Host with an empty library, for cases that open their own pages.
export async function launch(t, engine, prepare) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ui-controls-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive:true, force:true}); } }
  });
  prepare?.(home);
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await engine.launch();
  return {host, browser};
}
const withHistory = home => writeFileSync(path.join(home, 'host-state.json'), JSON.stringify({schema_version:1, state:{
  session_started_at:1, updated_at:1, session_played_file:'controls.json', session_users:['A'],
  current_item:r7Item('A0'), playlist:[r7Item('A1')],
  history:[{key:'history-1', title:'UI history fixture', display_title:'UI history fixture',
    original_url:'https://www.bilibili.com/video/BV1xx411c7mD', resolved_url:'https://www.bilibili.com/video/BV1xx411c7mD', requested_at:1}],
}}), 'utf8');
// A phone Host follows the browser's language on its first start. The cases read
// the Chinese page, also on a computer set to another language.
export async function open(t, engine, platform, {history = false, remote = false, locale = 'zh-CN'} = {}) {
  const {host, browser} = await launch(t, engine, history ? withHistory : null);
  if ((await host.api('/api/state')).session_flags?.startup_choice_pending) await host.api('/api/session/startup-choice', {choice:'continue'});
  if (!history) {
    await host.api('/api/session-users/add', {name:'A'});
    await host.api('/api/catalog/contributor-key', {key:'ui-control-fixture-key'});
  }
  const context = await browser.newContext({viewport:platform === 'desktop' ? {width:1280,height:800} : {width:393,height:844}, hasTouch:platform !== 'desktop', locale});
  if (!remote) await context.addCookies([...host.cookies].map(([name,value]) => ({name,value,url:host.base})));
  await context.addInitScript(() => { localStorage.setItem('bilikara.update.automatic', 'false'); localStorage.setItem('bilikara.cast.view', 'scan'); });
  await context.route('**/*', async route => {
    const u = new URL(route.request().url());
    if (u.origin !== host.base) return route.abort();
    if (!remote && ['/', '/index.html'].includes(u.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body:(await response.text()).replace('data-host-platform="android"', 'data-host-platform="' + platform + '"')});
    }
    // Offline catalog options only; navigation, modal state and controls are real.
    if (u.pathname === '/api/gatcha/pool-config') return route.fulfill({json:{ok:true, data:{scope:'pool',uid_weight:50,favlist_weight:50,
      excluded_uids:[],excluded_favlist_folders:[],uid_options:[{uid:'123',name:'Fixture UP',count:4}],favlist_folder_options:[{id:'456',title:'Fixture folder',count:2}]}}});
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.setDefaultTimeout(12000);
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(remote => typeof state !== 'undefined' && (remote || state.hasValidStateResponse) && state.data?.session_user_entries?.length === 1, remote);
  if (remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.locator('#remote-identity-input').fill('UI remote');
    await page.locator('#remote-identity-form button[type="submit"]').click();
    await page.locator('#remote-identity-modal').waitFor({state:'hidden'});
  }
  await page.evaluate(() => { window.__controlMediaNodes = [...document.querySelectorAll('video,audio')]; });
  t.after(() => assert.deepEqual(errors, []));
  return {page, host};
}
